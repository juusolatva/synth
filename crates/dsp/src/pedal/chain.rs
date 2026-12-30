//! A running pedal chain at the high rate. The knob is looked at once per
//! control period; the filters, gains, bias, gate and clean blend then move in
//! a line to where they belong, so that a turned knob does not step.

use super::adaa::Adaa;
use super::shaper::Curve;
use super::voicing::{Clip, First, STACK, STACKS, Voice, Voicing};
use crate::biquad::{BiquadCoeffs, StereoBiquad, process_cascade};
use crate::db::db_to_gain;
use crate::oversample::{MAX_FACTOR, Stereo};

/// Samples at the base rate between two looks at the knob.
pub(super) const CONTROL: u32 = 32;

const SECTIONS: usize = STACK * STACKS;

/// The most high-rate samples that go through at once: a control period.
pub(super) const LONGEST: usize = CONTROL as usize * MAX_FACTOR;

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

/// The chain of both channels, which share the knob. Nothing here allocates.
#[derive(Debug, Clone)]
pub(super) struct Chain {
    kind: Voice,
    /// The high rate, at which everything here runs.
    rate: f32,
    shape: Shape,
    filters: [StereoBiquad; SECTIONS],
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
    pub(super) fn new(kind: Voice, rate: f32) -> Self {
        Self {
            kind,
            rate,
            shape: Shape::of(&kind.voicing(0.0)),
            filters: std::array::from_fn(|_| StereoBiquad::new(BiquadCoeffs::IDENTITY)),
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
        self.filters.iter_mut().for_each(StereoBiquad::reset);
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

    /// True when nothing moves as long as the Drive stays at `drive_db`.
    pub(super) fn is_steady(&self, drive_db: f32) -> bool {
        let same = drive_db.to_bits() == self.glide.drive_db.to_bits();
        !self.fresh && self.glide.left == 0 && same
    }

    /// [`Chain::control`] for `frames` base samples of a steady chain.
    pub(super) fn skip_control(&mut self, frames: usize) {
        self.tick = (self.tick + frames as u32) % CONTROL;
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
    fn filter(&mut self, place: usize, run: &mut [Stereo]) {
        let from = place * STACK;
        let filters = &mut self.filters[from..from + self.shape.lens[place]];
        if run.len() > MAX_FACTOR {
            filter_long(filters, run);
            return;
        }
        for filter in filters {
            filter.process_run(run);
        }
    }

    #[inline]
    fn clip(&mut self, stage: usize, run: &mut [Stereo]) {
        let knee = self.now.knees[stage];
        #[cfg(test)]
        if self.naive {
            let value = |x| knee.curve.value(knee.gain * f64::from(x) + knee.bias);
            for v in run {
                *v = v.map(|x| (value(x) - knee.rest) as f32);
            }
            return;
        }
        let adaa = &mut self.clippers[stage];
        for v in run {
            let signal = v.map(|x| knee.gain * f64::from(x));
            let y = adaa.process(signal, knee.bias, knee.curve);
            *v = y.map(|y| (y - knee.rest) as f32);
        }
    }

    /// The high-rate samples of one base sample, in place. All must be finite.
    #[inline]
    pub(super) fn process(&mut self, run: &mut [Stereo]) {
        self.pass::<MAX_FACTOR>(run);
    }

    /// Those of several base samples, at most [`LONGEST`], through a steady
    /// chain.
    pub(super) fn process_long(&mut self, run: &mut [Stereo]) {
        self.pass::<LONGEST>(run);
    }

    /// At most `MOST` samples.
    #[inline]
    fn pass<const MOST: usize>(&mut self, run: &mut [Stereo]) {
        let mut input = [[0.0; 2]; MOST];
        input[..run.len()].copy_from_slice(run);
        self.filter(0, run);
        if self.shape.rectify {
            for v in &mut *run {
                *v = v.map(|a| a.abs() * 4.0 + a * 0.1);
            }
        } else {
            self.clip(0, run);
        }
        let clean = self.now.clean;
        for (v, x) in run.iter_mut().zip(&input) {
            *v = [v[0] + clean * x[0], v[1] + clean * x[1]];
        }
        self.filter(1, run);
        if self.shape.second {
            self.clip(1, run);
        }
        self.filter(2, run);
        let level = self.now.level;
        for v in run {
            *v = v.map(|y| y * level);
        }
    }
}

/// The filters one after another over at most [`LONGEST`] samples.
fn filter_long(filters: &mut [StereoBiquad], run: &mut [Stereo]) {
    if filters.is_empty() {
        return;
    }
    let (mut left, mut right) = ([0.0; LONGEST], [0.0; LONGEST]);
    for ((v, l), r) in run.iter().zip(&mut left).zip(&mut right) {
        [*l, *r] = *v;
    }
    let n = run.len();
    process_cascade(filters, &mut left[..n], &mut right[..n]);
    for ((v, l), r) in run.iter_mut().zip(left).zip(right) {
        *v = [l, r];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pedal::PedalKind;

    /// The numbers of a setting that move with the knob.
    fn numbers(set: &Setting) -> Vec<f64> {
        let filters = set.coeffs.iter();
        let filters = filters.flat_map(|c| [c.b0, c.b1, c.b2, c.a1, c.a2]);
        let knees = set.knees.iter().flat_map(|knee| {
            let gap = match knee.curve {
                Curve::Fuzz { gap } => f64::from(gap),
                Curve::Soft | Curve::Hard => 0.0,
            };
            [knee.gain, knee.bias, gap]
        });
        let rest = [f64::from(set.clean), f64::from(set.level)];
        filters.chain(knees).chain(rest).collect()
    }

    /// `got` is `share` of the way from `from` to `to` in every number.
    fn assert_on_the_line([from, to, got]: [&Setting; 3], share: f64, what: &str) {
        let ends = numbers(from).into_iter().zip(numbers(to));
        for (i, ((a, b), y)) in ends.zip(numbers(got)).enumerate() {
            let want = a + share * (b - a);
            let slack = 1e-5 * (1.0 + a.abs() + b.abs());
            assert!(
                (y - want).abs() <= slack,
                "{what}, number {i}: {y}, not {want}"
            );
        }
    }

    /// A turned knob is taken up at the next control period and then followed
    /// in a line: every number, the filters' too, moves by an even share of the
    /// way at each sample.
    #[test]
    fn a_turned_knob_moves_every_number_in_a_line() {
        for kind in PedalKind::ALL {
            let mut chain = Chain::new(Voice::Pedal(kind), 192_000.0);
            chain.control(0.0);
            let from = chain.now;
            let to = Setting::of(&chain.kind.voicing(36.0), chain.rate);
            for _ in 1..CONTROL {
                chain.control(36.0);
                assert_on_the_line([&from, &to, &chain.now], 0.0, "before");
            }
            for i in 1..=CONTROL {
                chain.control(36.0);
                let share = f64::from(i) / f64::from(CONTROL);
                let what = format!("{kind:?} at sample {i}");
                assert_on_the_line([&from, &to, &chain.now], share, &what);
            }
        }
    }
}
