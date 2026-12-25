//! The wash: a feedback delay network, filled with noise by each hit.

use std::f32::consts::PI;

use super::{Chain, WASH_TOTAL_S, biquad, db};
use crate::biquad::BiquadKind;
use crate::noise::WhiteNoise;

const LINES: usize = 16;
/// Longest delay over shortest.
const SPREAD: f32 = 2.6;

#[derive(Debug, Clone)]
pub(super) struct Wash {
    /// [`LINES`] rings of `ring` samples, one after the other.
    lines: Box<[f32]>,
    /// A power of two above the longest delay.
    ring: usize,
    len: [usize; LINES],
    // one one-pole loss filter per line: gain, pole and state
    g: [f32; LINES],
    a: [f32; LINES],
    lp: [f32; LINES],
    pos: usize,
    eq: [Chain<6>; 2],
}

impl Wash {
    pub(super) fn new(sample_rate: f32, r: &mut WhiteNoise) -> Self {
        let len = lengths(sample_rate, r);
        let longest = len.iter().copied().max().unwrap_or(1);
        let ring = (longest + 1).next_power_of_two();
        let (g, a) = losses(sample_rate, &len);
        Self {
            lines: vec![0.0; LINES * ring].into_boxed_slice(),
            ring,
            len,
            g,
            a,
            lp: [0.0; LINES],
            pos: 0,
            eq: [eq(sample_rate), eq(sample_rate)],
        }
    }

    /// Noise added over the whole loop, so it is all there at once.
    pub(super) fn hit(&mut self, amp: f32, rng: &mut WhiteNoise) {
        let mask = self.ring - 1;
        for (line, &n) in self.lines.chunks_exact_mut(self.ring).zip(&self.len) {
            for i in 1..=n {
                line[(self.pos + self.ring - i) & mask] += amp * rng.next_sample();
            }
        }
    }

    #[inline]
    pub(super) fn next_frame(&mut self) -> (f32, f32) {
        let (l, r) = self.network();
        (self.eq[0].run(l), self.eq[1].run(r))
    }

    #[inline]
    fn network(&mut self) -> (f32, f32) {
        let mask = self.ring - 1;
        let mut d = [0f32; LINES];
        for i in 0..LINES {
            let out = self.lines[i * self.ring + ((self.pos + self.ring - self.len[i]) & mask)];
            self.lp[i] = self.g[i] * out + self.a[i] * self.lp[i];
            d[i] = self.lp[i];
        }
        // two orthogonal sign patterns: left and right hear every resonance
        // differently
        let (mut l, mut r) = (0.0, 0.0);
        for (i, &x) in d.iter().enumerate() {
            l += if (i & 5).count_ones() & 1 == 0 { x } else { -x };
            r += if (i & 10).count_ones() & 1 == 0 {
                x
            } else {
                -x
            };
        }
        hadamard(&mut d);
        for (i, &x) in d.iter().enumerate() {
            self.lines[i * self.ring + self.pos] = x * 0.25;
        }
        self.pos = (self.pos + 1) & mask;
        (l * 0.25, r * 0.25)
    }

    pub(super) fn clear(&mut self) {
        self.lines.fill(0.0);
        self.lp = [0.0; LINES];
        self.pos = 0;
        self.eq.iter_mut().for_each(Chain::reset);
    }
}

#[inline]
fn hadamard(d: &mut [f32; LINES]) {
    let mut h = 1;
    while h < LINES {
        for i in 0..LINES {
            if i & h == 0 {
                let (p, q) = (d[i], d[i + h]);
                d[i] = p + q;
                d[i + h] = p - q;
            }
        }
        h *= 2;
    }
}

/// Delay line lengths: spread geometrically, jittered, odd.
fn lengths(sample_rate: f32, r: &mut WhiteNoise) -> [usize; LINES] {
    let step = |i: usize| SPREAD.powf(i as f32 / (LINES - 1) as f32);
    let shape: f32 = (0..LINES).map(step).sum();
    std::array::from_fn(|i| {
        let base = WASH_TOTAL_S * sample_rate / shape * step(i);
        (base * (1.0 + 0.03 * r.next_sample())) as usize | 1
    })
}

/// Gain and pole of each line's loss filter, fitted to the decay at 4 and
/// 12 kHz (lower when the sample rate cannot hold those).
fn losses(sample_rate: f32, len: &[usize; LINES]) -> ([f32; LINES], [f32; LINES]) {
    let (mut g, mut a) = ([0.0; LINES], [0.0; LINES]);
    let s = |hz: f32| (PI * hz / sample_rate).sin().powi(2);
    let s1 = s(4000f32.min(0.15 * sample_rate));
    let s2 = s(12000f32.min(0.45 * sample_rate));
    for i in 0..LINES {
        let t = len[i] as f32 / sample_rate;
        let (d1, d2) = (60.0 / 3.6 * t, 60.0 / 1.05 * t);
        let q = 10f32.powf((d2 - d1) / 10.0);
        let k = (q - 1.0) / (s2 - q * s1);
        a[i] = ((k + 2.0) - 2.0 * (k + 1.0).sqrt()) / k;
        g[i] = db(-(d1 - 10.0 * (1.0 + k * s1).log10())) * (1.0 - a[i]);
    }
    (g, a)
}

fn eq(sample_rate: f32) -> Chain<6> {
    use BiquadKind::{HighPass, HighShelf, LowPass, LowShelf, Peaking};
    let band = |kind, hz, q| biquad(sample_rate, kind, hz, q);
    Chain([
        band(HighPass, 500.0, 0.7),
        band(LowShelf { gain_db: -10.0 }, 3900.0, 0.9),
        band(LowPass, 13000.0, 0.6),
        band(LowPass, 13000.0, 1.3),
        band(Peaking { gain_db: -2.0 }, 5200.0, 1.6),
        band(HighShelf { gain_db: 0.0 }, 9000.0, 0.7),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At low rates the two fit frequencies would land on or past Nyquist and
    /// give a filter that is not a loss.
    #[test]
    fn loss_filters_are_stable_at_low_sample_rates() {
        for sample_rate in [8000.0, 16_000.0, 22_050.0] {
            let len = lengths(sample_rate, &mut WhiteNoise::new(17));
            let (g, a) = losses(sample_rate, &len);
            for (&g, &a) in g.iter().zip(&a) {
                assert!(g.is_finite() && g > 0.0, "{sample_rate}: gain {g}");
                assert!((0.0..1.0).contains(&a), "{sample_rate}: pole {a}");
            }
        }
    }
}
