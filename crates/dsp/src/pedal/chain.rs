//! A running pedal chain at the high rate. The knob is looked at once per
//! control period; the filters, gains, bias, gate and clean blend then move in
//! a line to where they belong, so that a turned knob does not step.

use super::PedalKind;
use super::adaa::Adaa;
use super::shaper::Curve;
use super::voicing::{Clip, First, STACK, STACKS, Voicing};
use crate::biquad::{Biquad, BiquadCoeffs};
use crate::db::db_to_gain;

/// Samples at the base rate between two looks at the knob.
pub(super) const CONTROL: u32 = 32;

const SECTIONS: usize = STACK * STACKS;

/// The numbers of a clipper that move with the knob.
#[derive(Debug, Clone, Copy)]
struct Knee {
    curve: Curve,
    /// As a factor.
    gain: f64,
    bias: f64,
    /// The curve at the bias, taken off again.
    rest: f64,
}

impl Knee {
    const OFF: Self = Self {
        curve: Curve::Soft,
        gain: 1.0,
        bias: 0.0,
        rest: 0.0,
    };

    fn of(clip: Clip) -> Self {
        let bias = f64::from(clip.bias);
        Self {
            curve: clip.curve,
            gain: f64::from(db_to_gain(clip.gain_db)),
            bias,
            rest: clip.curve.value(bias),
        }
    }

    /// The next point on the way from `self` to `to`, `left` steps before it.
    fn step_to(&mut self, to: &Self, left: f64) {
        self.gain += (to.gain - self.gain) / left;
        self.bias += (to.bias - self.bias) / left;
        if let (Curve::Fuzz { gap }, Curve::Fuzz { gap: end }) = (&mut self.curve, to.curve) {
            *gap += (end - *gap) / left as f32;
        }
        self.rest = self.curve.value(self.bias);
    }
}

/// Everything that moves with the knob.
#[derive(Debug, Clone, Copy)]
struct Setting {
    coeffs: [BiquadCoeffs; SECTIONS],
    knees: [Knee; 2],
    clean: f32,
    /// The output level, as a factor.
    level: f32,
}

impl Setting {
    const FLAT: Self = Self {
        coeffs: [BiquadCoeffs::IDENTITY; SECTIONS],
        knees: [Knee::OFF; 2],
        clean: 0.0,
        level: 1.0,
    };

    fn of(v: &Voicing, sample_rate: f32) -> Self {
        let mut set = Self::FLAT;
        let places = set.coeffs.as_chunks_mut::<STACK>().0;
        for (stack, out) in v.stacks.iter().zip(places) {
            for (f, c) in stack.filters.iter().take(stack.len).zip(out) {
                *c = f.design(sample_rate);
            }
        }
        if let First::Clip(clip) = v.first {
            set.knees[0] = Knee::of(clip);
        }
        if let Some(clip) = v.second {
            set.knees[1] = Knee::of(clip);
        }
        set.clean = v.clean;
        set.level = db_to_gain(v.level_db);
        set
    }

    /// Moves towards `to`, `left` steps before arriving. Every filter on the
    /// line between two stable ones is stable.
    fn step_to(&mut self, to: &Self, left: u32) {
        if left <= 1 {
            *self = *to;
            return;
        }
        let n = f64::from(left);
        let near = |from: &mut f64, to: f64| *from += (to - *from) / n;
        for (c, t) in self.coeffs.iter_mut().zip(&to.coeffs) {
            near(&mut c.b0, t.b0);
            near(&mut c.b1, t.b1);
            near(&mut c.b2, t.b2);
            near(&mut c.a1, t.a1);
            near(&mut c.a2, t.a2);
        }
        for (knee, to) in self.knees.iter_mut().zip(&to.knees) {
            knee.step_to(to, n);
        }
        self.clean += (to.clean - self.clean) / left as f32;
        self.level += (to.level - self.level) / left as f32;
    }
}

/// Where the knob was last seen and the way there.
#[derive(Debug, Clone, Copy)]
struct Glide {
    drive_db: f32,
    to: Setting,
    /// Base samples still to go.
    left: u32,
}

/// Which of a voicing's parts a kind has; the knob does not change these.
#[derive(Debug, Clone, Copy)]
struct Shape {
    lens: [usize; STACKS],
    rectify: bool,
    second: bool,
}

impl Shape {
    fn of(v: &Voicing) -> Self {
        Self {
            lens: v.stacks.map(|s| s.len),
            rectify: matches!(v.first, First::Rectify),
            second: v.second.is_some(),
        }
    }
}

/// One channel's chain. Nothing here allocates.
#[derive(Debug, Clone)]
pub(super) struct Chain {
    kind: PedalKind,
    /// The high rate, at which everything here runs.
    rate: f32,
    shape: Shape,
    filters: [Biquad; SECTIONS],
    clippers: [Adaa; 2],
    now: Setting,
    glide: Glide,
    /// Base samples into the control period.
    tick: u32,
    /// Nothing has played since the last reset: the knob is taken at once.
    fresh: bool,
    /// The curves read at each sample, to show what the antialiasing is for.
    #[cfg(test)]
    pub(super) naive: bool,
}

impl Chain {
    pub(super) fn new(kind: PedalKind, rate: f32) -> Self {
        Self {
            kind,
            rate,
            shape: Shape::of(&kind.voicing(0.0)),
            filters: std::array::from_fn(|_| Biquad::new(BiquadCoeffs::IDENTITY)),
            clippers: [Adaa::default(); 2],
            now: Setting::FLAT,
            glide: Glide {
                drive_db: 0.0,
                to: Setting::FLAT,
                left: 0,
            },
            tick: 0,
            fresh: true,
            #[cfg(test)]
            naive: false,
        }
    }

    pub(super) fn reset(&mut self) {
        self.filters.iter_mut().for_each(Biquad::reset);
        self.tick = 0;
        self.fresh = true;
    }

    /// Once per base sample, before its high-rate samples: follows the Drive.
    #[inline]
    pub(super) fn control(&mut self, drive_db: f32) {
        if self.fresh {
            self.settle(drive_db);
        } else if self.tick == 0 && drive_db.to_bits() != self.glide.drive_db.to_bits() {
            self.aim(drive_db);
        }
        self.tick = (self.tick + 1) % CONTROL;
        if self.glide.left > 0 {
            self.now.step_to(&self.glide.to, self.glide.left);
            self.glide.left -= 1;
            self.load();
        }
    }

    fn aim(&mut self, drive_db: f32) {
        self.glide = Glide {
            drive_db,
            to: Setting::of(&self.kind.voicing(drive_db), self.rate),
            left: CONTROL,
        };
    }

    /// Jumps to the Drive, with the clippers as after a long silence.
    fn settle(&mut self, drive_db: f32) {
        self.aim(drive_db);
        self.glide.left = 0;
        self.now = self.glide.to;
        for (adaa, knee) in self.clippers.iter_mut().zip(&self.now.knees) {
            adaa.settle(knee.bias, knee.curve);
        }
        self.load();
        self.fresh = false;
    }

    fn load(&mut self) {
        for (filter, c) in self.filters.iter_mut().zip(self.now.coeffs) {
            filter.set_coeffs(c);
        }
        for (adaa, knee) in self.clippers.iter_mut().zip(&self.now.knees) {
            adaa.retune(knee.bias, knee.curve);
        }
    }

    #[inline]
    fn filtered(&mut self, place: usize, x: f32) -> f32 {
        let from = place * STACK;
        self.filters[from..from + self.shape.lens[place]]
            .iter_mut()
            .fold(x, |y, f| f.process(y))
    }

    #[inline]
    fn clipped(&mut self, stage: usize, x: f32) -> f32 {
        let knee = &self.now.knees[stage];
        let signal = knee.gain * f64::from(x);
        #[cfg(test)]
        if self.naive {
            return (knee.curve.value(signal + knee.bias) - knee.rest) as f32;
        }
        let y = self.clippers[stage].process(signal, knee.bias, knee.curve);
        (y - knee.rest) as f32
    }

    /// One sample at the high rate.
    #[inline]
    pub(super) fn process(&mut self, x: f32) -> f32 {
        let a = self.filtered(0, x);
        let shaped = if self.shape.rectify {
            a.abs() * 4.0 + a * 0.1
        } else {
            self.clipped(0, a)
        };
        let b = self.filtered(1, shaped + self.now.clean * x);
        let c = if self.shape.second {
            self.clipped(1, b)
        } else {
            b
        };
        self.filtered(2, c) * self.now.level
    }
}
