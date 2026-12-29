//! The noise layer: the wash split into the ring's four bands, each coming up
//! on its own contour.

use super::wash::Wash;
use super::{SR, Stereo, Strike, biquad, db};
use crate::biquad::BiquadKind;

/// The ring's groups are split at the same places.
const SPLITS_HZ: [f32; 3] = [1000.0, 2500.0, 6000.0];
/// The level of each band at the hit (dB) and the time it takes to come up, s.
const RISE: [(f32, f32); 4] = [
    (-22.0, 0.035),
    (-18.0, 0.050),
    (-11.0, 0.050),
    (-6.0, 0.030),
];
/// Left into right and back: 0 is fully wide.
const BLEND: f32 = 0.12;
/// Q of each half of the crossover. Not the exact constant: the sound's bits
/// were fixed with this value.
#[allow(clippy::approx_constant)]
const SPLIT_Q: f32 = 0.7071;

/// The four bands of one strike.
pub(super) fn bands(strike: &mut Strike) -> [Stereo; 4] {
    let mut bands = split(raw(strike));
    shelve_top(&mut bands[3]);
    for (g, band) in bands.iter_mut().enumerate() {
        rise(band, g, strike.level);
    }
    bands
}

/// The wash as it comes out of the network, narrowed a little.
fn raw(strike: &mut Strike) -> Stereo {
    let mut wash = Wash::new();
    wash.hit(strike);
    let norm = (1.0 + BLEND * BLEND).sqrt().recip();
    (0..strike.frames)
        .map(|_| {
            let [l, r] = wash.next_frame();
            [(l + BLEND * r) * norm, (r + BLEND * l) * norm]
        })
        .collect()
}

/// Two identical filters in a row: a fourth order Linkwitz-Riley half.
fn lr4(x: &mut Stereo, ch: usize, kind: BiquadKind, hz: f32) {
    let mut pair = [biquad(kind, hz, SPLIT_Q), biquad(kind, hz, SPLIT_Q)];
    for v in x {
        v[ch] = pair.iter_mut().fold(v[ch], |a, b| b.process(a));
    }
}

fn split(mut rest: Stereo) -> [Stereo; 4] {
    let mut out: [Stereo; 4] = std::array::from_fn(|_| Vec::new());
    for (g, &hz) in SPLITS_HZ.iter().enumerate() {
        let mut low = rest.clone();
        for ch in 0..2 {
            lr4(&mut low, ch, BiquadKind::LowPass, hz);
            lr4(&mut rest, ch, BiquadKind::HighPass, hz);
        }
        out[g] = low;
    }
    out[3] = rest;
    out
}

fn shelve_top(x: &mut Stereo) {
    for ch in 0..2 {
        let mut shelf = biquad(BiquadKind::HighShelf { gain_db: -8.0 }, 10_000.0, 0.7);
        for v in x.iter_mut() {
            v[ch] = shelf.process(v[ch]);
        }
    }
}

/// The swell of band `g`. A soft hit swells less.
fn rise(x: &mut Stereo, g: usize, level: f32) {
    let (start_db, tau) = RISE[g];
    let start = db(start_db * (1.0 + level / 32.0).max(0.4));
    for (i, v) in x.iter_mut().enumerate() {
        let t = i as f32 / SR;
        let up = 1.0 - (-t / tau).exp();
        let mut k = start + (1.0 - start) * up * up;
        if g == 3 {
            // the top is held back early on
            k *= db(-6.0 * (-t / 0.35).exp());
        }
        v[0] *= k;
        v[1] *= k;
    }
}
