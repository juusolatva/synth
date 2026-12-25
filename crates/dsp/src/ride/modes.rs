//! The partials: decaying rotators, four side by side so they vectorise.

use std::f32::consts::{FRAC_1_SQRT_2, TAU};

use super::{BANDS, T60_S, db, gauss, unit};
use crate::noise::WhiteNoise;

const GROUPS: usize = 48;
/// Above this fraction of the sample rate a mode is muted.
const MAX_FREQ_RATIO: f32 = 0.45;
/// From here up no single mode may stand far above its neighbours: it whistles.
const HIGH_HZ: f32 = 4150.0;

#[derive(Debug, Clone, Copy, Default)]
struct Group {
    x: [f32; 4],
    y: [f32; 4],
    c: [f32; 4],
    s: [f32; 4],
    // independent complex gains for left and right
    lx: [f32; 4],
    ly: [f32; 4],
    rx: [f32; 4],
    ry: [f32; 4],
}

/// What every band is built with.
struct Build<'a> {
    sample_rate: f32,
    /// Picks the partials.
    rng: &'a mut WhiteNoise,
}

#[derive(Debug, Clone)]
pub(super) struct Modes {
    groups: [Group; GROUPS],
}

impl Modes {
    pub(super) fn new(sample_rate: f32, r: &mut WhiteNoise) -> Self {
        let mut modes = Self {
            groups: [Group::default(); GROUPS],
        };
        let mut build = Build {
            sample_rate,
            rng: r,
        };
        let mut first = 0;
        for &band in &BANDS {
            modes.fill(first, band, &mut build);
            first += band.3;
        }
        debug_assert_eq!(first, GROUPS * 4);
        modes
    }

    /// Makes the modes of one band, from mode number `first` on.
    fn fill(
        &mut self,
        first: usize,
        (lo, hi, level, n): (f32, f32, f32, usize),
        build: &mut Build,
    ) {
        let (sample_rate, r) = (build.sample_rate, &mut *build.rng);
        let mut weight = [0f32; 16];
        let top = if lo >= HIGH_HZ { 1.0 } else { 3.0 };
        for w in &mut weight[..n] {
            *w = 10f32.powf(gauss(r).min(top) * 0.5);
        }
        let sum: f32 = weight[..n].iter().sum();
        for (i, &w) in weight[..n].iter().enumerate() {
            let f = lo + (i as f32 + unit(r)) * (hi - lo) / n as f32;
            let radius = 10f32.powf(-3.0 / (t60_s(f) * sample_rate));
            let (sin, cos) = (TAU * f / sample_rate).sin_cos();
            // rms of a sine is amp/sqrt2: amp^2 = 2 * band power * share
            let amp = if f < MAX_FREQ_RATIO * sample_rate {
                (2.0 * w / sum).sqrt() * db(level)
            } else {
                0.0
            };
            let group = &mut self.groups[(first + i) / 4];
            let l = (first + i) % 4;
            group.c[l] = radius * cos;
            group.s[l] = radius * sin;
            let k = amp * FRAC_1_SQRT_2;
            group.lx[l] = k * gauss(r);
            group.ly[l] = k * gauss(r);
            group.rx[l] = k * gauss(r);
            group.ry[l] = k * gauss(r);
        }
    }

    /// Adds energy to every mode, each at a random phase and strength.
    pub(super) fn hit(&mut self, amp: f32, rng: &mut WhiteNoise) {
        for g in &mut self.groups {
            for l in 0..4 {
                let (s, c) = (TAU * unit(rng)).sin_cos();
                let k = amp * db(2.0 * rng.next_sample());
                g.x[l] += k * c;
                g.y[l] += k * s;
            }
        }
    }

    // on its own: folded into the caller, the whole voice runs at half speed
    #[inline(never)]
    pub(super) fn next_frame(&mut self) -> (f32, f32) {
        let (mut l, mut r) = ([0f32; 4], [0f32; 4]);
        for g in &mut self.groups {
            for i in 0..4 {
                let x = g.x[i] * g.c[i] - g.y[i] * g.s[i];
                let y = g.x[i] * g.s[i] + g.y[i] * g.c[i];
                g.x[i] = x;
                g.y[i] = y;
                l[i] += x * g.lx[i] - y * g.ly[i];
                r[i] += x * g.rx[i] - y * g.ry[i];
            }
        }
        (l.iter().sum(), r.iter().sum())
    }

    pub(super) fn housekeeping(&mut self) {
        for g in &mut self.groups {
            for i in 0..4 {
                if g.x[i].abs() + g.y[i].abs() < 1e-9 {
                    g.x[i] = 0.0;
                    g.y[i] = 0.0;
                }
            }
        }
    }

    pub(super) fn clear(&mut self) {
        for g in &mut self.groups {
            g.x = [0.0; 4];
            g.y = [0.0; 4];
        }
    }
}

/// The ring time at `f` Hz, from the curve (log interpolation).
fn t60_s(f: f32) -> f32 {
    let mut p = T60_S[0];
    for &q in &T60_S[1..] {
        if f <= q.0 {
            let u = ((f / p.0).ln() / (q.0 / p.0).ln()).clamp(0.0, 1.0);
            return p.1 * (q.1 / p.1).powf(u);
        }
        p = q;
    }
    p.1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each mode's frequency, read at a rate that holds them all, and its gains.
    fn modes_at(sample_rate: f32) -> Vec<(f32, [f32; 4])> {
        let modes = Modes::new(sample_rate, &mut WhiteNoise::new(17));
        modes
            .groups
            .iter()
            .flat_map(|g| {
                (0..4).map(move |i| {
                    let hz = g.s[i].atan2(g.c[i]) * sample_rate / TAU;
                    (hz, [g.lx[i], g.ly[i], g.rx[i], g.ry[i]])
                })
            })
            .collect()
    }

    /// A mode the rate cannot hold would fold back as a wrong tone. It still
    /// takes its random draws, so the others stay the same.
    #[test]
    fn modes_too_high_for_the_rate_are_muted_and_the_rest_unchanged() {
        let (all, low) = (modes_at(48_000.0), modes_at(8000.0));
        let limit = MAX_FREQ_RATIO * 8000.0;
        assert!(all.iter().any(|m| m.0 > limit));
        for (&(hz, gains), &(_, got)) in all.iter().zip(&low) {
            let want = if hz < limit { gains } else { [0.0; 4] };
            assert_eq!(got, want, "{hz} Hz");
        }
    }
}
