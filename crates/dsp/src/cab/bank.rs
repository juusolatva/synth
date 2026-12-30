//! One cabinet type as a running filter chain for both channels.

use super::CONTROL;
use super::voicing::{Knobs, SECTIONS, TYPES, designs};
use crate::biquad::{BiquadCoeffs, StereoBiquad, process_cascade};
use crate::coeff::flush;
use crate::db::db_to_gain;

/// Length of the reflection ring: the longest reflection of a type, 0.45 ms,
/// is 87 samples at 192 kHz.
pub(super) const RING: usize = 256;

type Coeffs = [BiquadCoeffs; SECTIONS];

const FLAT: Coeffs = [BiquadCoeffs::IDENTITY; SECTIONS];

/// Which type a bank plays, at which rate.
#[derive(Debug, Clone, Copy)]
pub(super) struct Spec {
    pub ty: usize,
    pub sample_rate: f32,
}

/// The reflection `y + gain * y[n - delay]`, the delay read between two
/// samples.
#[derive(Debug, Clone, Copy)]
struct Tap {
    whole: usize,
    frac: f32,
    gain: f32,
}

/// Coefficients moving in a line to `to`. Every point between two stable
/// filters is stable: the stable `(a1, a2)` form a triangle.
#[derive(Debug, Clone, Copy)]
struct Ramp {
    at: Coeffs,
    step: Coeffs,
    to: Coeffs,
    /// Samples left.
    left: usize,
}

impl Ramp {
    fn still(to: Coeffs) -> Self {
        Self {
            at: to,
            step: FLAT,
            to,
            left: 0,
        }
    }

    fn toward(at: Coeffs, to: Coeffs) -> Self {
        let per = |from: f64, to: f64| (to - from) / CONTROL as f64;
        let step = std::array::from_fn(|i| BiquadCoeffs {
            b0: per(at[i].b0, to[i].b0),
            b1: per(at[i].b1, to[i].b1),
            b2: per(at[i].b2, to[i].b2),
            a1: per(at[i].a1, to[i].a1),
            a2: per(at[i].a2, to[i].a2),
        });
        Self {
            at,
            step,
            to,
            left: CONTROL,
        }
    }

    /// Moves one sample. `false` once it has arrived.
    #[inline]
    fn advance(&mut self) -> bool {
        if self.left == 0 {
            return false;
        }
        self.left -= 1;
        if self.left == 0 {
            self.at = self.to;
            return true;
        }
        for (c, s) in self.at.iter_mut().zip(self.step) {
            c.b0 += s.b0;
            c.b1 += s.b1;
            c.b2 += s.b2;
            c.a1 += s.a1;
            c.a2 += s.a2;
        }
        true
    }
}

#[derive(Debug, Clone)]
pub(super) struct Bank {
    ty: usize,
    filters: [StereoBiquad; SECTIONS],
    ring: [[f32; RING]; 2],
    tap: Tap,
    /// The level trim of the type, as a factor.
    trim: f32,
    ramp: Ramp,
}

impl Bank {
    /// Passes the input through until [`Bank::configure`].
    pub fn new() -> Self {
        Self {
            ty: 0,
            filters: std::array::from_fn(|_| StereoBiquad::new(BiquadCoeffs::IDENTITY)),
            ring: [[0.0; RING]; 2],
            tap: Tap {
                whole: 1,
                frac: 0.0,
                gain: 0.0,
            },
            trim: 1.0,
            ramp: Ramp::still(FLAT),
        }
    }

    pub fn ty(&self) -> usize {
        self.ty
    }

    /// Takes the type and the knobs at once. The state is kept.
    pub fn configure(&mut self, spec: Spec, knobs: Knobs) {
        self.ty = spec.ty;
        let t = &TYPES[spec.ty];
        self.ramp = Ramp::still(designs(t, knobs, spec.sample_rate));
        self.load();
        let delay = (t.tap_ms * 0.001 * spec.sample_rate).clamp(1.0, (RING - 2) as f32);
        self.tap = Tap {
            whole: delay as usize,
            frac: delay - delay.floor(),
            gain: t.tap_gain,
        };
        self.trim = db_to_gain(t.trim_db);
    }

    /// Ramps to the filters of `knobs` over one control period.
    pub fn aim(&mut self, knobs: Knobs, sample_rate: f32) {
        let to = designs(&TYPES[self.ty], knobs, sample_rate);
        self.ramp = Ramp::toward(self.ramp.at, to);
    }

    fn load(&mut self) {
        for (filter, c) in self.filters.iter_mut().zip(self.ramp.at) {
            filter.set_coeffs(c);
        }
    }

    pub fn reset(&mut self) {
        self.filters.iter_mut().for_each(StereoBiquad::reset);
        self.ring = [[0.0; RING]; 2];
    }

    /// The next wet frame; `pos` is the write position of the rings.
    #[inline]
    pub fn frame(&mut self, x: [f32; 2], pos: usize) -> [f32; 2] {
        if self.ramp.advance() {
            self.load();
        }
        let y = self.filters.iter_mut().fold(x, |y, f| f.process(y));
        [0, 1].map(|ch| self.reflected(ch, pos, y[ch]))
    }

    /// True while the filters are on their way to other knobs.
    pub fn is_moving(&self) -> bool {
        self.ramp.left > 0
    }

    /// As [`Bank::frame`] for a run of samples in place, `pos` being the write
    /// position for the first. Only while the filters are not moving.
    pub fn run(&mut self, [left, right]: [&mut [f32]; 2], pos: usize) {
        process_cascade(&mut self.filters, left, right);
        for (i, (l, r)) in left.iter_mut().zip(right).enumerate() {
            let pos = (pos + i) % RING;
            *l = self.reflected(0, pos, *l);
            *r = self.reflected(1, pos, *r);
        }
    }

    /// `y` of one channel with the reflection and the level trim.
    #[inline]
    fn reflected(&mut self, ch: usize, pos: usize, y: f32) -> f32 {
        let ring = &mut self.ring[ch];
        ring[pos] = flush(y);
        let near = ring[(pos + RING - self.tap.whole) % RING];
        let far = ring[(pos + RING - self.tap.whole - 1) % RING];
        (y + self.tap.gain * (near + (far - near) * self.tap.frac)) * self.trim
    }
}
