//! The loop's numbers, in f64 and at control rate: how long a note rings, what
//! the loss pole and the loop gain must be for that, and how long the delay
//! line is once the delays of the filters are taken off the period.

use std::f64::consts::TAU;

use super::StringSettings;
use super::lines::lagrange;

/// Lowest pitch a string can have. The buffers are sized for it.
pub(super) const FLOOR_HZ: f64 = 27.5;
/// The highest pitch is the sample rate over this.
const CEILING_DIVISOR: f64 = 8.0;
/// The loop gain stays under 1 at DC.
const MAX_GAIN: f64 = 0.999_95;
/// The E2 that `decay_s` is stated at.
const DECAY_HZ: f64 = 82.4;
/// The rate the loss pole is stated at.
const POLE_RATE: f64 = 48_000.0;
/// The loss pole of the darkest string, at 48 kHz.
const DARK_POLE: f64 = 0.9333;
/// What palm muting moves the loss pole to, at 48 kHz.
const MUTE_POLE: f64 = 0.72;
/// T60 of a released note.
const RELEASE_T60_S: f64 = 0.09;
/// The shortest line the interpolator can read.
pub(super) const MIN_LINE: f32 = 2.0;

/// One of the two polarisations.
#[derive(Debug, Clone, Copy)]
pub(super) struct Side {
    /// Its detune as a share of the beating.
    detune: f64,
    /// Its decay time as a share of the string's.
    decay: f64,
}

pub(super) const SIDES: [Side; 2] = [
    Side {
        detune: -0.4,
        decay: 1.2,
    },
    Side {
        detune: 0.6,
        decay: 0.6,
    },
];
/// The level of each polarisation in the mix.
pub(super) const MIX: [f32; 2] = [0.58, 0.55];

/// A pitch.
#[derive(Debug, Clone, Copy, Default, PartialEq, PartialOrd)]
pub(super) struct Hz(pub(super) f32);

/// A sample rate.
#[derive(Debug, Clone, Copy)]
pub(super) struct Rate(pub(super) f32);

impl Hz {
    /// Limited to what a string can play at `rate`.
    pub(super) fn playable(self, rate: Rate) -> Self {
        let ceiling = rate.0 / CEILING_DIVISOR as f32;
        Self(crate::coeff::limit(self.0, FLOOR_HZ as f32, ceiling))
    }
}

/// Radians per sample.
#[derive(Debug, Clone, Copy)]
pub(super) struct Angle(pub(super) f64);

/// The coefficient of the loss filter `(1-b) / (1 - b z^-1)`.
#[derive(Debug, Clone, Copy)]
pub(super) struct Pole(pub(super) f64);

impl Pole {
    /// Gain and phase delay in samples at `w`.
    pub(super) fn response(self, Angle(w): Angle) -> (f64, f64) {
        let (sin, cos) = w.sin_cos();
        let (re, im) = (1.0 - self.0 * cos, self.0 * sin);
        ((1.0 - self.0) / re.hypot(im), im.atan2(re) / w)
    }

    /// The pole that loses at low frequencies, per trip, what this one loses at
    /// 48 kHz, so that brightness does not depend on the sample rate.
    fn at(self, rate: Rate) -> Self {
        let b48 = self.0;
        let s = b48 / (1.0 - b48).powi(2) * (f64::from(rate.0) / POLE_RATE).powi(2);
        Self(2.0 * s / (2.0 * s + 1.0 + (4.0 * s + 1.0).sqrt()))
    }
}

/// How one note of a string rings.
#[derive(Debug, Clone, Copy)]
pub(super) struct Tone {
    /// T60 of the string, before the polarisations scale it.
    t60_s: f64,
    /// The loss pole as it would be at 48 kHz.
    pub(super) b48: f64,
}

impl Tone {
    pub(super) fn new(settings: &StringSettings, Hz(hz): Hz) -> Self {
        let decay_s = f64::from(settings.decay_s);
        let mute = f64::from(settings.mute);
        let ratio = DECAY_HZ / f64::from(hz);
        let open_s = decay_s * ratio.powf(0.55);
        let muted_s = 0.04 * decay_s * ratio.powf(0.3);
        let open_pole = DARK_POLE * (1.0 - f64::from(settings.brightness));
        // muting never brightens a string that is darker already
        let muted_pole = open_pole.max(MUTE_POLE);
        Self {
            t60_s: open_s * (muted_s / open_s).powf(mute),
            b48: open_pole + (muted_pole - open_pole) * mute,
        }
    }
}

/// One polarisation's loop.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Coeffs {
    /// The loss pole.
    pub(super) b: f32,
    /// Loop gain of a held note.
    pub(super) held: f32,
    /// Loop gain of a released note.
    pub(super) released: f32,
    /// Phase delay of the pole in samples, taken off the period.
    tau: f32,
    /// The detune of this polarisation as a frequency ratio.
    detune: f32,
}

impl Coeffs {
    /// The delay line's length for `hz`, holding the pole's delay as designed.
    pub(super) fn line(&self, hz: Hz, rate: Rate) -> f32 {
        let hz = Hz(hz.0 * self.detune).playable(rate);
        (rate.0 / hz.0 - self.tau).max(MIN_LINE)
    }
}

/// What both polarisations share when they are designed.
#[derive(Debug, Clone, Copy)]
pub(super) struct Design {
    pub(super) tone: Tone,
    pub(super) hz: Hz,
    pub(super) beat_cents: f32,
    pub(super) rate: Rate,
}

impl Design {
    pub(super) fn polarisation(&self, side: &Side) -> Coeffs {
        let sample_rate = f64::from(self.rate.0);
        let detune = 2f64.powf(side.detune * f64::from(self.beat_cents) / 1200.0);
        let hz = f64::from(Hz(self.hz.0 * detune as f32).playable(self.rate).0);
        let w = Angle(TAU * hz / sample_rate);
        let t60_s = self.tone.t60_s * side.decay;
        let need = |t60_s: f64| 10f64.powf(-3.0 / (hz * t60_s));
        let (b, tau, gain) = fit_pole(
            Trip {
                need: need(t60_s),
                w,
                period: sample_rate / hz,
            },
            Pole(self.tone.b48).at(self.rate),
        );
        let loop_gain = |t60_s: f64| (need(t60_s) / gain).min(MAX_GAIN) as f32;
        Coeffs {
            b: b.0 as f32,
            held: loop_gain(t60_s),
            released: loop_gain(t60_s.min(RELEASE_T60_S)),
            tau: tau as f32,
            detune: detune as f32,
        }
    }
}

/// One trip round the loop at the fundamental.
#[derive(Debug, Clone, Copy)]
struct Trip {
    /// The gain the whole trip must have.
    need: f64,
    w: Angle,
    period: f64,
}

/// The pole (at most `wanted`), its phase delay, and the gain of pole and
/// interpolator together. The interpolator's loss depends on the delay the
/// pole leaves, so it takes two passes.
fn fit_pole(trip: Trip, wanted: Pole) -> (Pole, f64, f64) {
    let (mut b, mut tau, mut read) = (wanted, 0.0, 1.0);
    for _ in 0..2 {
        b = Pole(b.0.min(pole_limit(trip, read)));
        tau = b.response(trip.w).1;
        let line = (trip.period - tau).max(f64::from(MIN_LINE));
        read = lagrange_gain(trip, line);
    }
    (b, tau, b.response(trip.w).0 * read)
}

/// The gain of the interpolator for a line of this length.
fn lagrange_gain(trip: Trip, line: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (k, c) in lagrange(1.0 + line.fract() as f32).into_iter().enumerate() {
        let (sin, cos) = (trip.w.0 * k as f64).sin_cos();
        re += f64::from(c) * cos;
        im += f64::from(c) * sin;
    }
    re.hypot(im)
}

/// The largest pole whose gain, with the interpolator's `read`, still leaves
/// the trip its gain: a high note must not lose more to the pole than its whole
/// decay allows.
fn pole_limit(trip: Trip, read: f64) -> f64 {
    let m = trip.need / (MAX_GAIN * read);
    if m >= 1.0 {
        return 0.0;
    }
    let a = 1.0 - m * m;
    let h = 1.0 - m * m * trip.w.0.cos();
    // The smaller root as a / (h + root), not (h - root) / a: for a long decay
    // h and the root are nearly equal, and their difference loses digits.
    (a / (h + (h * h - a * a).max(0.0).sqrt())).clamp(0.0, 0.999)
}
