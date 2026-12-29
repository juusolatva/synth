//! The bell: a few strong upper mid partials, each with a fast and a slow
//! decay.

use super::modes::{self, Mode};
use super::{Partial, Stereo, Strike, db, gauss, pan, unit};
use crate::noise::WhiteNoise;

/// (count, low Hz, high Hz).
const BANDS: [(usize, f32, f32); 3] = [
    (2, 1500.0, 2800.0),
    (7, 2900.0, 5000.0),
    (1, 5200.0, 6500.0),
];
/// Ring times in seconds of the fast and the slow part.
const FAST_T60_S: f32 = 0.55;
const SLOW_T60_S: f32 = 3.8;
/// The slow part's share of each partial.
const SLOW_SHARE: f32 = 0.11;
/// How far the ring times of the partials spread, in octaves.
const T60_SPREAD: f32 = 0.15;
/// How the bell speaks: the part still to come at the strike, and its time.
const RISE_DEPTH: f32 = 0.7;
const RISE_S: f32 = 0.035;

/// The fixed partials. Their `t60` is a factor on the two ring times.
pub(super) fn partials(r: &mut WhiteNoise) -> Vec<Partial> {
    let mut out = Vec::new();
    for (count, lo, hi) in BANDS {
        for i in 0..count {
            // one in each log slice, so that they never crowd into one tone
            let u = (i as f32 + 0.15 + 0.7 * unit(r)) / count as f32;
            let hz = lo * (hi / lo).powf(u);
            let amp = 10f32.powf(gauss(r).clamp(-1.0, 1.0) * 0.18);
            let life = 2f32.powf(T60_SPREAD * gauss(r).clamp(-1.5, 1.5));
            // a close pair: metal, not a test tone
            for (df, a) in [(0.0, 1.0), (3.0 + 9.0 * unit(r), 0.45)] {
                out.push(Partial {
                    hz: hz + df,
                    amp: amp * a,
                    t60: life,
                    rise_s: 0.0,
                    // nearer the middle than the wash
                    pan: {
                        let [l, q] = pan(r, 1.0);
                        [0.95 * l + 0.2 * q, 0.2 * l + 0.95 * q]
                    },
                });
            }
        }
    }
    out
}

pub(super) fn render(partials: &[Partial], strike: &mut Strike) -> Stereo {
    let level = strike.level;
    // a soft hit rings shorter, by as much as the ring does
    let shorter = (1.0 + level / 45.0).max(0.5);
    let mut modes = Vec::new();
    for p in partials {
        let tilt = if p.hz > 2500.0 { 0.95 } else { 0.7 };
        let k = db(level * tilt) * p.amp * db(1.5 * strike.rng.next_sample());
        let phase = 0.5 * strike.rng.next_sample();
        for (t60, share) in [(FAST_T60_S, 1.0 - SLOW_SHARE), (SLOW_T60_S, SLOW_SHARE)] {
            modes.push(Mode {
                hz: p.hz,
                t60: t60 * p.t60 * shorter,
                rise_s: RISE_S,
                rise: RISE_DEPTH,
                gain: [k * share * p.pan[0], k * share * p.pan[1]],
                phase,
                start: 0,
            });
        }
    }
    modes::render(&mut modes, strike.frames)
}
