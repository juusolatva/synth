//! Feedback from the amp, without an amp: a held note turns towards its octave.
//! The string's level is taken early in the note; later sines at one, two and
//! three times the pitch come in at that level while the string steps back.

use std::f64::consts::TAU;

use crate::ramp::LinearRamp;

/// The level is measured between these times after the pluck.
const MEASURE_S: (f32, f32) = (0.3, 0.6);
/// The turn starts when the level is known and takes this long.
const RISE_S: f32 = 1.3;
/// Full scale of both gains, and so the longest the sines take to end.
const FALL_S: f32 = 0.03;
/// How much the string steps back at full feedback.
const DUCK: f32 = 0.6;
/// The fundamental, the octave and the twelfth. The pitch ceiling of the string
/// keeps the third at 0.375 of the sample rate, so none needs leaving out.
const PARTIALS: [f32; 3] = [0.6, 0.7, 0.12];

#[derive(Debug, Clone)]
pub(super) struct Bloom {
    /// Samples since the pluck.
    since: u32,
    /// The measuring window in samples.
    window: (u32, u32),
    squares: f32,
    /// Amplitude of a sine as strong as the string was, 0 until measured.
    pub(super) level: f32,
    released: bool,
    string_gain: LinearRamp,
    pub(super) sine_gain: LinearRamp,
    /// A rotating pair, so the sines cost no libm call per sample.
    sine: (f32, f32),
    turn: (f32, f32),
}

impl Bloom {
    pub(super) fn new(sample_rate: f32) -> Self {
        Self {
            since: 0,
            window: (
                (MEASURE_S.0 * sample_rate) as u32,
                (MEASURE_S.1 * sample_rate) as u32,
            ),
            squares: 0.0,
            level: 0.0,
            released: false,
            string_gain: LinearRamp::new(1.0, FALL_S, sample_rate),
            sine_gain: LinearRamp::new(0.0, FALL_S, sample_rate),
            sine: (0.0, 1.0),
            turn: (0.0, 1.0),
        }
    }

    /// A new pluck: the turn starts over. What sounds of it ramps away.
    pub(super) fn restart(&mut self) {
        self.since = 0;
        self.squares = 0.0;
        self.level = 0.0;
        self.released = false;
        self.string_gain.set_target(1.0);
        self.sine_gain.set_target(0.0);
    }

    /// The note is held again: the turn goes on from the next tick.
    pub(super) fn hold(&mut self) {
        self.released = false;
    }

    pub(super) fn release(&mut self) {
        self.released = true;
        self.sine_gain.set_target(0.0);
    }

    /// True while the sines sound or are still to come.
    pub(super) fn is_active(&self, feedback: f32) -> bool {
        let coming = !self.released && feedback > 0.0 && self.level > 1e-4;
        coming || self.sine_gain.value() > 0.0
    }

    /// Sets the gains and the sines' pitch for the next control span.
    pub(super) fn tick(&mut self, feedback: f32, hz: f32, sample_rate: f32) {
        let (sin, cos) = (TAU * f64::from(hz) / f64::from(sample_rate)).sin_cos();
        self.turn = (sin as f32, cos as f32);
        // pull the pair back onto the circle before rounding moves it off
        let (s, c) = self.sine;
        let fix = 1.5 - 0.5 * (s * s + c * c);
        self.sine = (s * fix, c * fix);
        if self.released || self.since < self.window.1 {
            return;
        }
        if self.level == 0.0 {
            let count = (self.window.1 - self.window.0).max(1) as f32;
            self.level = (2.0 * self.squares / count).sqrt().min(1.0);
        }
        let t = (self.since - self.window.1) as f32 / (RISE_S * sample_rate);
        let t = t.min(1.0);
        let turned = t * t * (3.0 - 2.0 * t) * feedback;
        self.string_gain.set_target(1.0 - DUCK * turned);
        self.sine_gain.set_target(turned * self.level);
    }

    /// The string's sample with the turn applied.
    #[inline]
    pub(super) fn process(&mut self, string: f32) -> f32 {
        if (self.window.0..self.window.1).contains(&self.since) {
            self.squares += string * string;
        }
        self.since = self.since.saturating_add(1);
        let out = string * self.string_gain.next_value();
        let gain = self.sine_gain.next_value();
        if gain == 0.0 {
            return out;
        }
        out + gain * self.partials()
    }

    #[inline]
    fn partials(&mut self) -> f32 {
        let ((s, c), (ds, dc)) = (self.sine, self.turn);
        self.sine = (s * dc + c * ds, c * dc - s * ds);
        let octave = 2.0 * s * c;
        let twelfth = s * (3.0 - 4.0 * s * s);
        PARTIALS[0] * s + PARTIALS[1] * octave + PARTIALS[2] * twelfth
    }
}
