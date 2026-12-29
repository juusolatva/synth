//! The ring: dense inharmonic partials in close pairs, in four bands.

use std::f32::consts::TAU;

use super::modes::{self, Mode};
use super::{Partial, Stereo, Strike, db, gauss, pan, unit};
use crate::noise::WhiteNoise;

pub(super) const GROUPS: usize = 4;
/// How long the ring lasts, on every group's time.
const RING_SCALE: f32 = 1.35;

/// One band of partials.
pub(super) struct RingGroup {
    lo_hz: f32,
    hi_hz: f32,
    partials: usize,
    t60_s: f32,
    rise_s: f32,
    /// The part still to come at the strike.
    rise_depth: f32,
    /// The share of the band's energy against the noise.
    pub(super) share: f32,
    /// How much of a soft hit's level the band loses.
    soft_exponent: f32,
}

#[rustfmt::skip]
pub(super) const RING_GROUPS: [RingGroup; GROUPS] = [
    RingGroup { lo_hz: 260.0, hi_hz: 1000.0, partials: 20, t60_s: 4.0, rise_s: 0.012, rise_depth: 0.9, share: 0.30, soft_exponent: 0.6 },
    RingGroup { lo_hz: 1000.0, hi_hz: 2500.0, partials: 90, t60_s: 4.8, rise_s: 0.028, rise_depth: 0.7, share: 0.45, soft_exponent: 0.75 },
    RingGroup { lo_hz: 2500.0, hi_hz: 6000.0, partials: 270, t60_s: 4.0, rise_s: 0.090, rise_depth: 0.9, share: 0.55, soft_exponent: 0.95 },
    RingGroup { lo_hz: 6000.0, hi_hz: 13000.0, partials: 240, t60_s: 2.6, rise_s: 0.120, rise_depth: 0.85, share: 0.38, soft_exponent: 1.2 },
];

/// The fixed partials of every group.
pub(super) fn partials(r: &mut WhiteNoise) -> [Vec<Partial>; GROUPS] {
    std::array::from_fn(|g| group_partials(&RING_GROUPS[g], r))
}

fn group_partials(group: &RingGroup, r: &mut WhiteNoise) -> Vec<Partial> {
    let clusters = group.partials / 2;
    let width = group.hi_hz - group.lo_hz;
    let mut out = Vec::with_capacity(group.partials);
    for i in 0..clusters {
        let f = group.lo_hz + (i as f32 + unit(r)) * width / clusters as f32;
        // no single line far above its neighbours: no whistle
        let amp = 10f32.powf(gauss(r).min(0.6) * 0.34) * (8000.0 / f).min(1.0);
        // the top rings less long, and nothing there is left standing alone
        let top = (7000.0 / f).min(1.0);
        // no partial may outlast the ones around it: a lone late tone sounds
        // like a bell that will not stop
        let t60 = group.t60_s * top * RING_SCALE * 2f32.powf(0.6 * gauss(r).clamp(-1.6, 0.0));
        let rise_s = group.rise_s * 2f32.powf(0.6 * gauss(r).clamp(-1.5, 1.5));
        let apart = 0.8 + 3.2 * unit(r);
        for (df, a) in [(0.0, 1.0), (apart, 0.55 + 0.4 * unit(r))] {
            out.push(Partial {
                hz: f + df,
                amp: amp * a,
                t60,
                rise_s,
                pan: pan(r, 1.0),
            });
        }
    }
    out
}

/// One group struck. A soft hit is darker, shorter, and more of it is there at
/// once.
pub(super) fn render(partials: &[Partial], group: &RingGroup, strike: &mut Strike) -> Stereo {
    let level = strike.level;
    let amp = db(level * group.soft_exponent);
    let shorter = (1.0 + level / 45.0).max(0.5);
    let depth = group.rise_depth * (1.0 + level / 32.0).max(0.4);
    let mut modes: Vec<Mode> = partials
        .iter()
        .map(|p| {
            let k = amp * p.amp * db(1.5 * strike.rng.next_sample());
            Mode {
                hz: p.hz,
                t60: p.t60 * shorter,
                rise_s: p.rise_s,
                rise: depth,
                gain: [k * p.pan[0], k * p.pan[1]],
                phase: TAU * unit(&mut strike.rng),
                start: 0,
            }
        })
        .collect();
    modes::render(&mut modes, strike.frames)
}
