//! The speaker cabinets of the cabinet effect (PLAN.md 5.3), made from filters
//! only: no recorded impulse response. Every type is the same chain of nine
//! biquads and one feed-forward reflection, so a type is a set of numbers
//! ([`voicing`]) and a change of type crossfades two such chains. An amp
//! ([`crate::pedal::Amp`]) can stand in front of the speaker; a change of it
//! crossfades in the same way.
//!
//! Nothing allocates after [`Cabinet::new`], and the output does not depend on
//! how the input is cut into calls.

use crate::coeff::{limit, sanitize};
use crate::db::db_to_gain;
use crate::pedal::AmpKind;
use crate::smoothed::Smoothed;

mod bank;
mod side;
pub mod voicing;

use side::{Next, Side};
use voicing::{Knobs, TYPES};

/// Samples between two looks at the knobs and the type: the filters are
/// designed at most this often and ramped between.
const CONTROL: usize = 32;
/// Length of the crossfade of a change of type or amp.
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
    sides: [Side; 2],
    live: usize,
    fade: Option<Fade>,
    fade_step: f32,
    /// The type last asked for; a running fade finishes before it is followed.
    want: usize,
    /// The amp last asked for, followed like the type.
    want_amp: Option<AmpKind>,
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
            sides: [Side::new(), Side::new()],
            live: 0,
            fade: None,
            fade_step: 0.0,
            want: voicing::DEFAULT_TYPE,
            want_amp: None,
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

    /// The amp before the speaker: 0 is none, then [`AmpKind::ALL`]; larger
    /// ones take the last.
    pub fn set_amp(&mut self, amp: usize) {
        let kinds = &AmpKind::ALL;
        self.want_amp = amp.checked_sub(1).map(|i| kinds[i.min(kinds.len() - 1)]);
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
        self.sides.iter_mut().for_each(|side| side.bank.reset());
        self.fade = None;
        self.tick = 0;
        self.pos = 0;
        self.fresh = true;
    }

    /// Jumps to every knob, and the type and amp asked for.
    fn settle(&mut self) {
        self.glides.snap();
        self.applied = self.glides.knobs();
        let spec = self.spec(self.want);
        let side = &mut self.sides[self.live];
        side.set_amp(self.want_amp, self.sr);
        side.bank.configure(spec, self.applied);
        self.fresh = false;
    }

    fn spec(&self, ty: usize) -> bank::Spec {
        bank::Spec {
            ty,
            sample_rate: self.sr,
        }
    }

    /// Once per control period: glides the filter knobs and starts a change of
    /// type or amp that is due.
    fn control(&mut self) {
        self.glides.tone.next_value();
        self.glides.res_db.next_value();
        let knobs = self.glides.knobs();
        if knobs != self.applied {
            self.applied = knobs;
            self.sides[self.live].bank.aim(knobs, self.sr);
            if self.fade.is_some() {
                self.sides[1 - self.live].bank.aim(knobs, self.sr);
            }
        }
        if self.fade.is_none() && self.change_due() {
            self.start_fade(knobs);
        }
    }

    fn change_due(&self) -> bool {
        let live = &self.sides[self.live];
        self.want != live.bank.ty() || self.want_amp != live.amp_kind()
    }

    fn start_fade(&mut self, knobs: Knobs) {
        let next = Next {
            amp: self.want_amp,
            spec: self.spec(self.want),
            knobs,
        };
        let [first, second] = &mut self.sides;
        let (live, other) = if self.live == 0 {
            (first, second)
        } else {
            (second, first)
        };
        other.follow(live, next);
        self.fade = Some(Fade { weight: 0.0 });
    }

    /// Filters `left` and `right` in place, as far as the shorter one goes.
    /// Samples that are not finite count as silence, huge ones are limited.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.fresh {
            self.settle();
        }
        let n = left.len().min(right.len());
        let (mut left, mut right) = (&mut left[..n], &mut right[..n]);
        while !left.is_empty() {
            if self.tick == 0 {
                self.control();
            }
            let (l, r);
            let span = (CONTROL - self.tick).min(left.len());
            (l, left) = left.split_at_mut(span);
            (r, right) = right.split_at_mut(span);
            for x in l.iter_mut().chain(&mut *r) {
                *x = limit(sanitize(*x), -MAX_INPUT, MAX_INPUT);
            }
            self.span(l, r);
            self.tick = (self.tick + span) % CONTROL;
        }
    }

    /// Samples within one control period.
    fn span(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.fade.is_some() || self.sides[self.live].bank.is_moving() {
            for (l, r) in left.iter_mut().zip(right) {
                [*l, *r] = self.frame([*l, *r]);
            }
            return;
        }
        let n = left.len();
        let mut wet = [[0.0; CONTROL]; 2];
        let [wet_left, wet_right] = &mut wet;
        wet_left[..n].copy_from_slice(left);
        wet_right[..n].copy_from_slice(right);
        let run = [&mut wet_left[..n], &mut wet_right[..n]];
        self.sides[self.live].run(run, self.pos);
        self.pos = (self.pos + n) % bank::RING;
        for (i, (l, r)) in left.iter_mut().zip(right).enumerate() {
            [*l, *r] = self.blend([*l, *r], [wet[0][i], wet[1][i]]);
        }
    }

    #[inline]
    fn frame(&mut self, x: [f32; 2]) -> [f32; 2] {
        let mut wet = self.sides[self.live].frame(x, self.pos);
        if let Some(mut fade) = self.fade {
            fade.weight = (fade.weight + self.fade_step).min(1.0);
            let next = self.sides[1 - self.live].frame(x, self.pos);
            wet = [0, 1].map(|ch| wet[ch] + (next[ch] - wet[ch]) * fade.weight);
            self.fade = Some(fade);
            if fade.weight >= 1.0 {
                self.live = 1 - self.live;
                self.fade = None;
            }
        }
        self.pos = (self.pos + 1) % bank::RING;
        self.blend(x, wet)
    }

    /// The dry and the wet frame at the output level and the mix.
    #[inline]
    fn blend(&mut self, x: [f32; 2], wet: [f32; 2]) -> [f32; 2] {
        let mix = self.glides.mix.next_value();
        let out = self.glides.out.next_value();
        [0, 1].map(|ch| x[ch] * (1.0 - mix) + wet[ch] * out * mix)
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_amp;
