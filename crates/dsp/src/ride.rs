//! Ride cymbal (PLAN.md 3.3): rotating modes for the low partials and a few
//! high ones, a 16-line feedback delay network for the dense wash, and a short
//! noise tick for the strike. A hit adds to whatever still rings.
//!
//! [`Ride::new`] allocates; nothing else does. The caller ends the sound with
//! [`Ride::clear`] and runs under [`crate::denormal::FtzGuard`].

mod modes;
mod tick;
mod wash;

#[cfg(test)]
mod tests;

use std::f32::consts::TAU;

use crate::biquad::{Band, Biquad, BiquadCoeffs, BiquadKind};
use crate::noise::WhiteNoise;
use modes::Modes;
use tick::Tick;
use wash::Wash;

/// The output gain the levels below were balanced with.
pub const LEVEL: f32 = 1.585;

// The cymbal. These are a coarse level and decay curve; the partials are random
// within it. The seed picks them, so every instance is the same cymbal.
const SEED: u32 = 17;
/// (low Hz, high Hz, new power per hard hit in dB re full scale, mode count).
const BANDS: [(f32, f32, f32, usize); 25] = [
    (195.0, 230.0, -69.0, 2),
    (230.0, 300.0, -41.5, 9),
    (300.0, 385.0, -42.0, 10),
    (385.0, 430.0, -52.0, 3),
    (430.0, 495.0, -41.0, 7),
    (495.0, 640.0, -53.0, 6),
    (640.0, 765.0, -48.0, 8),
    (765.0, 900.0, -58.0, 3),
    (900.0, 1080.0, -51.0, 9),
    (1080.0, 1370.0, -56.0, 5),
    (1370.0, 1580.0, -42.0, 12),
    (1580.0, 1960.0, -51.0, 6),
    (1960.0, 2060.0, -42.0, 8),
    (2060.0, 2630.0, -49.0, 10),
    (2630.0, 2900.0, -49.5, 8),
    (2900.0, 3130.0, -57.0, 3),
    (3130.0, 3360.0, -44.0, 9),
    (3360.0, 4150.0, -43.0, 10),
    // from here the modes only add some clearer tones on top of the wash
    (4150.0, 5000.0, -45.5, 12),
    (5000.0, 6000.0, -46.5, 12),
    (6000.0, 7000.0, -42.5, 10),
    (7000.0, 8500.0, -41.5, 10),
    (8500.0, 10000.0, -41.0, 8),
    (10000.0, 11500.0, -41.0, 6),
    (11500.0, 13000.0, -40.0, 6),
];
/// Ring time (T60) in seconds against Hz.
const T60_S: [(f32, f32); 11] = [
    (150.0, 3.0),
    (300.0, 4.0),
    (900.0, 5.0),
    (1500.0, 6.0),
    (2400.0, 6.0),
    (3300.0, 5.5),
    (4200.0, 3.6),
    (6000.0, 2.0),
    (7800.0, 1.45),
    (10500.0, 0.95),
    (13000.0, 0.65),
];
/// Sum of the delay line lengths: how dense the wash is.
const WASH_TOTAL_S: f32 = 0.14;
const WASH_DB: f32 = -26.0;
const TICK_DB: f32 = -16.0;

/// The sample rate the noise levels are stated at.
const REFERENCE_RATE: f32 = 48_000.0;

#[derive(Debug, Clone)]
pub struct Ride {
    modes: Modes,
    wash: Wash,
    tick: Tick,
    /// The chance in each hit.
    rng: WhiteNoise,
    /// Keeps the noise at the same power per Hz at every sample rate.
    noise_gain: f32,
}

impl Ride {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        // one generator for the whole build: the order of its draws is part of
        // the sound
        let mut build = WhiteNoise::new(SEED);
        let modes = Modes::new(sample_rate, &mut build);
        let wash = Wash::new(sample_rate, &mut build);
        Self {
            modes,
            wash,
            tick: Tick::new(sample_rate),
            rng: WhiteNoise::new(SEED ^ 0x5151),
            noise_gain: (sample_rate / REFERENCE_RATE).sqrt(),
        }
    }

    /// Adds one strike to whatever still rings. `level_db` 0 is a hard hit;
    /// softer hits are also a little darker. A level that is not finite is
    /// ignored, as it would stay in the ring for good.
    pub fn hit(&mut self, level_db: f32) {
        if !level_db.is_finite() {
            return;
        }
        self.modes.hit(db(level_db), &mut self.rng);
        // the wash loses less than the tick on a soft hit, hence the darkness
        let wash = db(WASH_DB + level_db + self.rng.next_sample());
        self.wash.hit(wash * self.noise_gain, &mut self.rng);
        let tick = db(TICK_DB + level_db * 1.2 + 0.8 * self.rng.next_sample());
        self.tick.hit(tick * self.noise_gain);
    }

    /// The next stereo frame, without [`LEVEL`].
    #[inline]
    pub fn next_frame(&mut self) -> (f32, f32) {
        let (l, r) = self.modes.next_frame();
        let (wash_l, wash_r) = self.wash.next_frame();
        self.tick.add_to((l + wash_l, r + wash_r))
    }

    /// Call every 64 frames or so: stops dead modes before they turn denormal.
    pub fn housekeeping(&mut self) {
        self.modes.housekeeping();
    }

    /// Silences everything at once. The random generators run on.
    pub fn clear(&mut self) {
        self.modes.clear();
        self.wash.clear();
        self.tick.clear();
    }
}

#[derive(Debug, Clone)]
struct Chain<const N: usize>([Biquad; N]);

impl<const N: usize> Chain<N> {
    #[inline]
    fn run(&mut self, mut v: f32) -> f32 {
        for b in &mut self.0 {
            v = b.process(v);
        }
        v
    }

    fn reset(&mut self) {
        self.0.iter_mut().for_each(Biquad::reset);
    }
}

fn biquad(sample_rate: f32, kind: BiquadKind, freq_hz: f32, q: f32) -> Biquad {
    let band = Band {
        sample_rate,
        freq_hz,
        q,
    };
    Biquad::new(BiquadCoeffs::design(kind, band))
}

/// Uniform in 0..1.
fn unit(r: &mut WhiteNoise) -> f32 {
    0.5 * (r.next_sample() + 1.0)
}

/// Standard normal (Box-Muller).
fn gauss(r: &mut WhiteNoise) -> f32 {
    (-2.0 * (1.0 - unit(r)).max(1e-7).ln()).sqrt() * (TAU * unit(r)).cos()
}

/// dB to gain with no silence floor, unlike [`crate::db::db_to_gain`].
fn db(x: f32) -> f32 {
    10f32.powf(x / 20.0)
}
