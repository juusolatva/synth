//! Flutter: each band rises and falls on its own, a few times a second, partly
//! with its neighbours, as the coupled modes of a struck plate do. A chain of
//! bell filters whose gains move, so nothing cancels in between.

use std::f32::consts::TAU;

use super::{SR, unit};
use crate::biquad::{Band, BiquadCoeffs, BiquadKind, StereoBiquad};
use crate::noise::WhiteNoise;

/// Centres of the bands, Hz: about third octaves, 800 Hz and up.
const BANDS_HZ: [f32; 13] = [
    800.0, 1000.0, 1300.0, 1650.0, 2100.0, 2650.0, 3350.0, 4250.0, 5400.0, 6800.0, 8600.0,
    11_000.0, 14_000.0,
];
const BANDS: usize = BANDS_HZ.len();
/// Width of each band's bell filter.
const Q: f32 = 3.5;
/// Rms of each band's slow level movement, dB.
const DEPTH_DB: f32 = 1.0;
/// How much of each neighbour's movement a band takes.
const SHARE: f32 = 0.08;
/// A fixed dip in one band, around 11 kHz.
const DIP: (usize, f32) = (11, -3.5);
const WAVES: usize = 6;
/// Frames between two gain changes.
const STEP: usize = 64;

/// The slow waves of one band: (Hz, amplitude, phase) each.
type Waves = [(f32, f32, f32); WAVES];

/// Waves from 1 to 10 Hz, scaled to unit rms together.
fn waves(rng: &mut WhiteNoise) -> Waves {
    let mut w: Waves = std::array::from_fn(|i| {
        let hz = 10f32.powf((i as f32 + unit(rng)) / WAVES as f32);
        (hz, hz.powf(-0.25), TAU * unit(rng))
    });
    let rms = (w.iter().map(|v| v.1 * v.1).sum::<f32>() / 2.0).sqrt();
    w.iter_mut().for_each(|v| v.1 /= rms);
    w
}

fn design(band: usize, gain_db: f32) -> BiquadCoeffs {
    let at = Band {
        sample_rate: SR,
        freq_hz: BANDS_HZ[band],
        q: Q,
    };
    BiquadCoeffs::design(BiquadKind::Peaking { gain_db }, at)
}

/// The gain of every band at `t` seconds.
fn gains_db(waves: &[Waves; BANDS], t: f32) -> [f32; BANDS] {
    let own: [f32; BANDS] = std::array::from_fn(|b| {
        waves[b]
            .iter()
            .map(|&(hz, a, p)| a * (TAU * hz * t + p).sin())
            .sum()
    });
    // the strike itself does not flutter
    let depth = DEPTH_DB * (1.0 - (-t / 0.08).exp());
    std::array::from_fn(|b| {
        let below = if b > 0 { own[b - 1] } else { 0.0 };
        let above = own.get(b + 1).copied().unwrap_or(0.0);
        let v = (own[b] + SHARE * (below + above)) / (1.0 + 2.0 * SHARE * SHARE).sqrt();
        let dip = if b == DIP.0 { DIP.1 } else { 0.0 };
        dip + depth * v
    })
}

pub(super) fn apply(x: &mut [[f32; 2]], rng: &mut WhiteNoise) {
    let waves: [Waves; BANDS] = std::array::from_fn(|_| waves(rng));
    let mut bells: [StereoBiquad; BANDS] =
        std::array::from_fn(|b| StereoBiquad::new(design(b, 0.0)));
    for (block, chunk) in x.chunks_mut(STEP).enumerate() {
        let gains = gains_db(&waves, (block * STEP) as f32 / SR);
        for (b, (bell, gain_db)) in bells.iter_mut().zip(gains).enumerate() {
            bell.set_coeffs(design(b, gain_db));
            bell.process_run(chunk);
        }
    }
}
