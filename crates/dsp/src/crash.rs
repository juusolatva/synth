//! Crash cymbal (PLAN.md 3.3). A hit is calculated whole into a stereo buffer
//! from four layers (bell, stick, ring and noise wash), so that playing it only
//! adds the buffer up. Calculating takes far too long for the audio thread.
//!
//! Always calculated at [`SAMPLE_RATE`]: the noise and the number of random
//! draws depend on the rate, so another rate would be another cymbal. Use
//! [`crate::resample`] for other device rates.
//!
//! The order of the random draws is part of the sound.

mod bell;
mod calibrate;
mod flutter;
mod modes;
mod noise;
mod ring;
mod stick;
mod wash;

#[cfg(test)]
mod tests;

use std::f32::consts::TAU;

use crate::biquad::{Band, Biquad, BiquadCoeffs, BiquadKind};
use crate::denormal::FtzGuard;
use crate::noise::WhiteNoise;

/// The rate every buffer is calculated at.
pub const SAMPLE_RATE: u32 = 48_000;
/// The length of one buffer in frames: 6 s.
pub const FRAMES: usize = 6 * SAMPLE_RATE as usize;

const SR: f32 = SAMPLE_RATE as f32;
/// The end of a buffer fades to silence over this.
const FADE_S: f32 = 0.5;
const LEVEL: f32 = 0.085;
/// Picks the fixed partials, so every instance is the same cymbal.
const CYMBAL_SEED: u32 = 0x00C1_2A57;

/// How hard the cymbal is struck.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strength {
    Hard,
    Medium,
    Soft,
}

impl Strength {
    /// Loudest first.
    pub const ALL: [Self; 3] = [Self::Hard, Self::Medium, Self::Soft];

    /// The hit level in dB under a hard hit.
    #[must_use]
    pub const fn level_db(self) -> f32 {
        match self {
            Self::Hard => 0.0,
            Self::Medium => -8.0,
            Self::Soft => -16.0,
        }
    }
}

/// One of the takes of a strength, which differ only by chance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Variation(u8);

impl Variation {
    pub const COUNT: usize = 3;
    pub const ALL: [Self; Self::COUNT] = [Self(0), Self(1), Self(2)];

    /// Wraps around, so that a hit counter can be passed as it is.
    #[must_use]
    pub const fn new(n: usize) -> Self {
        Self((n % Self::COUNT) as u8)
    }

    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

type Stereo = Vec<[f32; 2]>;

/// One fixed partial of the cymbal.
#[derive(Debug, Clone, Copy)]
struct Partial {
    hz: f32,
    amp: f32,
    t60: f32,
    rise_s: f32,
    pan: [f32; 2],
}

/// What one strike is calculated from.
struct Strike {
    /// dB under a hard hit.
    level: f32,
    /// The chance in this hit.
    rng: WhiteNoise,
    /// The length of the layer being calculated.
    frames: usize,
}

/// The gains that set the layers against each other.
#[derive(Debug, Clone, Copy)]
struct Gains {
    ring: [f32; ring::GROUPS],
    noise: [f32; ring::GROUPS],
    /// Contact and knock.
    stick: [f32; 2],
    bell: f32,
}

/// The layers of one hit before their gains, except the wash, which is the
/// ring and the noise already mixed.
struct Layers {
    wash: Stereo,
    /// Contact and knock; shorter than the rest.
    stick: [Stereo; 2],
    bell: Stereo,
}

/// One cymbal: its fixed partials and the layer gains. It never changes after
/// [`Cymbal::new`], so threads can share it.
#[derive(Debug, Clone)]
pub struct Cymbal {
    ring: [Vec<Partial>; ring::GROUPS],
    bell: Vec<Partial>,
    gains: Gains,
}

impl Cymbal {
    /// Builds the partials and balances the layers on a hard hit.
    #[must_use]
    pub fn new() -> Self {
        let _ftz = FtzGuard::new();
        let mut build = WhiteNoise::new(CYMBAL_SEED);
        let ring = ring::partials(&mut build);
        let bell = bell::partials(&mut build);
        let mut cymbal = Self {
            ring,
            bell,
            gains: Gains {
                ring: [1.0; ring::GROUPS],
                noise: [1.0; ring::GROUPS],
                stick: [1.0; 2],
                bell: 1.0,
            },
        };
        cymbal.calibrate();
        cymbal
    }

    /// One strike of [`FRAMES`] stereo frames at [`SAMPLE_RATE`]. The same
    /// arguments give the same bits. Allocates and takes a while.
    #[must_use]
    pub fn hit(&self, strength: Strength, variation: Variation) -> Vec<[f32; 2]> {
        let _ftz = FtzGuard::new();
        let layers = self.layers(strength, variation);
        let mut out = vec![[0.0f32; 2]; FRAMES];
        add_scaled(&mut out, &layers.wash, 1.0);
        for (part, gain) in layers.stick.iter().zip(self.gains.stick) {
            add_scaled(&mut out, part, gain);
        }
        add_scaled(&mut out, &layers.bell, self.gains.bell);
        fade_out(&mut out);
        for v in out.iter_mut().flatten() {
            *v *= LEVEL;
        }
        out
    }

    fn layers(&self, strength: Strength, variation: Variation) -> Layers {
        let level = strength.level_db();
        let seed = 0x5151 + 7919 * variation.index() as u32 + (-level) as u32 * 31;
        let mut strike = Strike {
            level,
            rng: WhiteNoise::new(seed),
            frames: FRAMES,
        };
        let wash = self.wash_layer(&mut strike);
        strike.frames = (0.3 * SR) as usize;
        let stick = stick::render(&mut strike);
        strike.frames = FRAMES;
        let bell = bell::render(&self.bell, &mut strike);
        Layers { wash, stick, bell }
    }

    /// Noise and ring, which flutter together, apart from the strike.
    fn wash_layer(&self, strike: &mut Strike) -> Stereo {
        let mut wash = vec![[0.0f32; 2]; strike.frames];
        for (band, gain) in noise::bands(strike).iter().zip(self.gains.noise) {
            add_scaled(&mut wash, band, gain);
        }
        for (g, gain) in self.gains.ring.into_iter().enumerate() {
            let group = ring::render(&self.ring[g], &ring::RING_GROUPS[g], strike);
            add_scaled(&mut wash, &group, gain);
        }
        flutter::apply(&mut wash, &mut strike.rng);
        wash
    }
}

impl Default for Cymbal {
    fn default() -> Self {
        Self::new()
    }
}

/// Adds `x` into the start of `out`.
fn add_scaled(out: &mut [[f32; 2]], x: &[[f32; 2]], gain: f32) {
    for (o, v) in out.iter_mut().zip(x) {
        o[0] += gain * v[0];
        o[1] += gain * v[1];
    }
}

fn fade_out(out: &mut [[f32; 2]]) {
    let fade = (FADE_S * SR) as usize;
    for (i, frame) in out.iter_mut().rev().take(fade).enumerate() {
        let k = i as f32 / fade as f32;
        frame[0] *= k;
        frame[1] *= k;
    }
}

/// The summed power of both channels between two times.
fn energy(x: &[[f32; 2]], from_s: f32, to_s: f32) -> f32 {
    let (a, z) = ((from_s * SR) as usize, (to_s * SR) as usize);
    x[a..z]
        .iter()
        .map(|v| v[0] * v[0] + v[1] * v[1])
        .sum::<f32>()
        .max(1e-20)
}

fn biquad(kind: BiquadKind, freq_hz: f32, q: f32) -> Biquad {
    let band = Band {
        sample_rate: SR,
        freq_hz,
        q,
    };
    Biquad::new(BiquadCoeffs::design(kind, band))
}

/// dB to gain with no silence floor, unlike [`crate::db::db_to_gain`].
fn db(x: f32) -> f32 {
    10f32.powf(x / 20.0)
}

/// Uniform in 0..1.
fn unit(r: &mut WhiteNoise) -> f32 {
    0.5 * (r.next_sample() + 1.0)
}

/// Standard normal (Box-Muller).
fn gauss(r: &mut WhiteNoise) -> f32 {
    (-2.0 * (1.0 - unit(r)).max(1e-7).ln()).sqrt() * (TAU * unit(r)).cos()
}

/// Left and right gains of one mode, correlation about 0.5.
fn pan(r: &mut WhiteNoise, amp: f32) -> [f32; 2] {
    let c = gauss(r);
    [
        amp * (0.71 * c + 0.71 * gauss(r)),
        amp * (0.71 * c + 0.71 * gauss(r)),
    ]
}
