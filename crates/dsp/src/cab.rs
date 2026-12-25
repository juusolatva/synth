//! The speaker cabinets of the cabinet effect (PLAN.md 5.3), made from filters
//! only: no recorded impulse response. Every type is the same chain of nine
//! biquads and one feed-forward reflection, so a type is a set of numbers
//! ([`voicing`]) and a change of type crossfades two such chains.
//!
//! Nothing allocates after [`Cabinet::new`], and the output does not depend on
//! how the input is cut into calls.

use crate::coeff::{limit, sanitize};
use crate::db::db_to_gain;
use crate::smoothed::Smoothed;

mod bank;
pub mod voicing;

use bank::Bank;
use voicing::{Knobs, TYPES};

/// Samples between two looks at the knobs and the type: the filters are
/// designed at most this often and ramped between.
const CONTROL: usize = 32;
/// Length of the crossfade of a type change.
const FADE_S: f32 = 0.020;
/// Time constant of every knob.
const SMOOTH_S: f32 = 0.020;
/// Inputs are limited to this, far beyond any signal, so that no filter can
/// overflow.
const MAX_INPUT: f32 = 1e6;

/// The knobs, each gliding to its target. `tone` and `res_db` shape the
/// filters and move once per control period, the others once per sample.
#[derive(Debug, Clone, Copy)]
struct Glides {
    tone: Smoothed,
    res_db: Smoothed,
    mix: Smoothed,
    /// The output gain, as a factor.
    out: Smoothed,
}

impl Glides {
    fn new(sr: f32) -> Self {
        let slow = |value| Smoothed::new(value, SMOOTH_S, sr / CONTROL as f32);
        let knobs = Knobs::DEFAULT;
        Self {
            tone: slow(knobs.tone),
            res_db: slow(knobs.res_db),
            mix: Smoothed::new(1.0, SMOOTH_S, sr),
            out: Smoothed::new(1.0, SMOOTH_S, sr),
        }
    }

    fn set_rate(&mut self, sr: f32) {
        self.tone.set_time(SMOOTH_S, sr / CONTROL as f32);
        self.res_db.set_time(SMOOTH_S, sr / CONTROL as f32);
        self.mix.set_time(SMOOTH_S, sr);
        self.out.set_time(SMOOTH_S, sr);
    }

    fn snap(&mut self) {
        for g in [
            &mut self.tone,
            &mut self.res_db,
            &mut self.mix,
            &mut self.out,
        ] {
            g.snap(g.target());
        }
    }

    fn knobs(&self) -> Knobs {
        Knobs {
            tone: self.tone.value(),
            res_db: self.res_db.value(),
        }
    }
}

/// A running change from the live bank to the other one.
#[derive(Debug, Clone, Copy)]
struct Fade {
    /// Weight of the other bank.
    weight: f32,
}

/// A stereo speaker cabinet with mic position, low resonance, dry/wet mix and
/// output level.
#[derive(Debug, Clone)]
pub struct Cabinet {
    sr: f32,
    banks: [Bank; 2],
    live: usize,
    fade: Option<Fade>,
    fade_step: f32,
    /// The type last asked for; a running fade finishes before it is followed.
    want: usize,
    glides: Glides,
    /// The knobs the banks were last designed for.
    applied: Knobs,
    /// Samples into the control period.
    tick: usize,
    /// Write position of the reflection rings.
    pos: usize,
    /// Nothing has played since the last reset: the next call jumps to every
    /// knob.
    fresh: bool,
}

impl Cabinet {
    /// A cabinet of the default type and knobs.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let mut cab = Self {
            sr: sample_rate,
            banks: [Bank::new(), Bank::new()],
            live: 0,
            fade: None,
            fade_step: 0.0,
            want: voicing::DEFAULT_TYPE,
            glides: Glides::new(sample_rate),
            applied: Knobs::DEFAULT,
            tick: 0,
            pos: 0,
            fresh: true,
        };
        cab.set_sample_rate(sample_rate);
        cab
    }

    /// Takes a new sample rate and resets; the knobs keep their targets.
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        self.sr = sample_rate;
        self.fade_step = 1.0 / (FADE_S * sample_rate).max(1.0);
        self.glides.set_rate(sample_rate);
        self.reset();
    }

    /// The type, an index into [`voicing::TYPES`]; larger ones take the last.
    pub fn set_type(&mut self, ty: usize) {
        self.want = ty.min(TYPES.len() - 1);
    }

    /// Mic position: 0 at the centre of the cone, 1 at its edge.
    pub fn set_tone(&mut self, tone: f32) {
        self.glides.tone.set_target(tone);
    }

    /// Added to the low resonance of the type.
    pub fn set_low_res_db(&mut self, db: f32) {
        self.glides.res_db.set_target(db);
    }

    pub fn set_mix(&mut self, mix: f32) {
        self.glides.mix.set_target(mix);
    }

    /// Level of the wet signal.
    pub fn set_output_db(&mut self, db: f32) {
        self.glides.out.set_target(db_to_gain(db));
    }

    /// Clears every filter. Cheap and allocation free.
    pub fn reset(&mut self) {
        self.banks.iter_mut().for_each(Bank::reset);
        self.fade = None;
        self.tick = 0;
        self.pos = 0;
        self.fresh = true;
    }

    /// Jumps to every knob and the type asked for.
    fn settle(&mut self) {
        self.glides.snap();
        self.applied = self.glides.knobs();
        self.banks[self.live].configure(self.spec(self.want), self.applied);
        self.fresh = false;
    }

    fn spec(&self, ty: usize) -> bank::Spec {
        bank::Spec {
            ty,
            sample_rate: self.sr,
        }
    }

    /// Once per control period: glides the filter knobs and starts a change of
    /// type that is due.
    fn control(&mut self) {
        self.glides.tone.next_value();
        self.glides.res_db.next_value();
        let knobs = self.glides.knobs();
        if knobs != self.applied {
            self.applied = knobs;
            self.banks[self.live].aim(knobs, self.sr);
            if self.fade.is_some() {
                self.banks[1 - self.live].aim(knobs, self.sr);
            }
        }
        if self.fade.is_none() && self.want != self.banks[self.live].ty() {
            let spec = self.spec(self.want);
            let other = &mut self.banks[1 - self.live];
            other.reset();
            other.configure(spec, knobs);
            self.fade = Some(Fade { weight: 0.0 });
        }
    }

    /// Filters `left` and `right` in place, as far as the shorter one goes.
    /// Samples that are not finite count as silence, huge ones are limited.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.fresh {
            self.settle();
        }
        for (l, r) in left.iter_mut().zip(right) {
            [*l, *r] = self.frame([*l, *r].map(|x| limit(sanitize(x), -MAX_INPUT, MAX_INPUT)));
        }
    }

    #[inline]
    fn frame(&mut self, x: [f32; 2]) -> [f32; 2] {
        if self.tick == 0 {
            self.control();
        }
        self.tick = (self.tick + 1) % CONTROL;
        let mut wet = self.banks[self.live].frame(x, self.pos);
        if let Some(mut fade) = self.fade {
            fade.weight = (fade.weight + self.fade_step).min(1.0);
            let next = self.banks[1 - self.live].frame(x, self.pos);
            wet = [0, 1].map(|ch| wet[ch] + (next[ch] - wet[ch]) * fade.weight);
            self.fade = Some(fade);
            if fade.weight >= 1.0 {
                self.live = 1 - self.live;
                self.fade = None;
            }
        }
        self.pos = (self.pos + 1) % bank::RING;
        let mix = self.glides.mix.next_value();
        let out = self.glides.out.next_value();
        [0, 1].map(|ch| x[ch] * (1.0 - mix) + wet[ch] * out * mix)
    }
}

#[cfg(test)]
mod tests;
