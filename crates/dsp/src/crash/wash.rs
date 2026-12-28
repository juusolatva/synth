//! The wash: a 16-line feedback delay network, about as many modes per Hz as
//! its delays add up to in seconds. A hit fills the lines at once (mostly the
//! low mids) and then feeds the highs in while they swell.

use std::f32::consts::{PI, TAU};

use super::{SR, Strike, biquad, db};
use crate::biquad::{Band, Biquad, BiquadCoeffs, BiquadKind, StereoBiquad};
use crate::noise::WhiteNoise;

const LINES: usize = 16;
/// Picks the delay lengths, the signs and the feeds.
const SEED: u32 = 37;
/// Longest delay over shortest.
const SPREAD: f32 = 2.8;
/// Sum of the delay line lengths, s.
const TOTAL_S: f32 = 0.75;
/// Ring time: (Hz, T60 s) at a low and a high fit point.
const T60: [(f32, f32); 2] = [(2000.0, 4.0), (10_000.0, 2.2)];
/// Share of the high power that is there at once.
const AT_ONCE: f32 = 0.09;
/// Time constant of the swell of 2.5-6.5 kHz and above 6.5 kHz, s.
const SWELL_S: [f32; 2] = [0.032, 0.075];
/// Below this the lines are not fed, only filled.
const FILL_SPLIT_HZ: f32 = 2000.0;
const FEED_SPLIT_HZ: [f32; 2] = [2500.0, 6500.0];
/// A feed this far down is over.
const DONE: f32 = 1e-2;

/// Moves every frequency of [`FILTERS`].
const EQ_SCALE: f32 = 1.22;
/// The output filters: (kind, Hz before [`EQ_SCALE`], Q).
#[rustfmt::skip]
const FILTERS: [(BiquadKind, f32, f32); 8] = [
    (BiquadKind::HighPass, 340.0, 2.5),
    (BiquadKind::HighPass, 1700.0, 0.54),
    (BiquadKind::Peaking { gain_db: 4.8 }, 600.0, 0.7),
    (BiquadKind::Peaking { gain_db: -14.0 }, 1550.0, 0.46),
    (BiquadKind::Peaking { gain_db: 3.2 }, 2700.0, 2.5),
    (BiquadKind::Peaking { gain_db: -8.2 }, 12000.0, 2.5),
    (BiquadKind::LowPass, 5900.0, 0.6),
    (BiquadKind::LowPass, 15700.0, 0.78),
];
/// A last shelf over all of it.
const TILT: (BiquadKind, f32, f32) = (BiquadKind::HighShelf { gain_db: 1.0 }, 7000.0, 0.7);
const STAGES: usize = FILTERS.len() + 1;

/// One of the two noise sources that feed half the lines each.
struct Feed {
    rng: WhiteNoise,
    split: [Biquad; 2],
}

impl Feed {
    fn new(seed: u32) -> Self {
        Self {
            rng: WhiteNoise::new(seed),
            split: FEED_SPLIT_HZ.map(|hz| biquad(BiquadKind::LowPass, hz, 0.71)),
        }
    }

    #[inline]
    fn next(&mut self, env: [f32; 2]) -> f32 {
        let n = self.rng.next_sample();
        let low = self.split[0].process(n);
        let mid = self.split[1].process(n);
        env[0] * (mid - low) + env[1] * (n - mid)
    }
}

pub(super) struct Wash {
    lines: Vec<f32>,
    start: [usize; LINES],
    len: [usize; LINES],
    at: [usize; LINES],
    // one one-pole loss filter per line: gain, pole and state
    g: [f32; LINES],
    a: [f32; LINES],
    lp: [f32; LINES],
    sign: [f32; LINES],
    feed: [Feed; 2],
    env: [f32; 2],
    k: [f32; 2],
    eq: [StereoBiquad; STAGES],
    /// Makes the wash have unit power after the filters.
    norm: f32,
}

impl Wash {
    pub(super) fn new() -> Self {
        let mut r = WhiteNoise::new(SEED);
        let len = lengths(&mut r);
        let mut start = [0; LINES];
        let mut total = 0;
        for i in 0..LINES {
            start[i] = total;
            total += len[i];
        }
        let (g, a) = losses(&len);
        let coeffs = filters();
        Self {
            lines: vec![0.0; total],
            start,
            len,
            at: [0; LINES],
            g,
            a,
            lp: [0.0; LINES],
            sign: std::array::from_fn(|_| if r.next_sample() < 0.0 { -1.0 } else { 1.0 }),
            feed: [1, 2].map(|i| Feed::new(SEED * 101 + i)),
            env: [0.0; 2],
            k: [0.0; 2],
            eq: coeffs.map(StereoBiquad::new),
            // uniform noise has variance 1/3
            norm: (3.0 / noise_power(coeffs)).sqrt(),
        }
    }

    /// One strike, on a network that is silent.
    pub(super) fn hit(&mut self, strike: &mut Strike) {
        // softer hits lose top (below) more than loudness
        let amp = self.norm * db(0.65 * strike.level);
        self.fill(amp, strike);
        // energy fed with power exp(-t / tau) adds up to tau, spread over all
        // the lines' samples
        let quicker = (1.0 + strike.level / 40.0).clamp(0.5, 1.2);
        for (band, soft) in [0.45, 0.9].into_iter().enumerate() {
            let samples = SWELL_S[band] * quicker * SR;
            let share = 1.0 - AT_ONCE;
            self.env[band] = amp
                * (share * self.lines.len() as f32 / (LINES as f32 * samples)).sqrt()
                * db(strike.level * soft);
            self.k[band] = (-0.5 / samples).exp();
        }
    }

    /// The part of a hit that is there at once.
    fn fill(&mut self, amp: f32, strike: &mut Strike) {
        let flat = AT_ONCE.sqrt() * db(0.9 * strike.level);
        let low = 1.0 - AT_ONCE.sqrt();
        let pole = (-TAU * FILL_SPLIT_HZ / SR).exp();
        let mut held = 0.0;
        for v in &mut self.lines {
            let n = strike.rng.next_sample();
            held = n + pole * (held - n);
            *v += amp * (flat * n + low * held);
        }
    }

    #[inline]
    pub(super) fn next_frame(&mut self) -> [f32; 2] {
        let mut v = self.network();
        for stage in &mut self.eq {
            v = stage.process(v);
        }
        v
    }

    #[inline]
    fn network(&mut self) -> [f32; 2] {
        let mut slot = [0usize; LINES];
        let mut d = self.read_lines(&mut slot);
        let out = taps(&d);
        hadamard(&mut d);
        let fed = self.fed();
        for (i, &x) in d.iter().enumerate() {
            self.lines[slot[i]] = x * 0.25 + self.sign[i] * fed[i / 8];
        }
        out
    }

    /// The end of every line through its loss filter, and where it was read,
    /// which is where the line is written next.
    #[inline]
    fn read_lines(&mut self, slot: &mut [usize; LINES]) -> [f32; LINES] {
        let mut d = [0f32; LINES];
        for i in 0..LINES {
            slot[i] = self.start[i] + self.at[i];
            let out = self.lines[slot[i]];
            self.lp[i] = self.g[i] * out + self.a[i] * self.lp[i];
            d[i] = self.lp[i];
            self.at[i] += 1;
            if self.at[i] == self.len[i] {
                self.at[i] = 0;
            }
        }
        d
    }

    /// The next sample of both feeds, while they last.
    #[inline]
    fn fed(&mut self) -> [f32; 2] {
        if self.env[0] + self.env[1] <= DONE * self.norm {
            return [0.0; 2];
        }
        let env = self.env;
        let fed = [self.feed[0].next(env), self.feed[1].next(env)];
        self.env[0] *= self.k[0];
        self.env[1] *= self.k[1];
        fed
    }
}

/// Left and right out of the line ends.
#[inline]
fn taps(d: &[f32; LINES]) -> [f32; 2] {
    let (mut l, mut r) = (0.0, 0.0);
    for (i, &x) in d.iter().enumerate() {
        // a bent sign pattern: a matrix row here would repeat the output at
        // -12 dB after one line's length
        let bent = (i & (i >> 1) & 1) ^ ((i >> 2) & (i >> 3) & 1);
        l += if bent == 0 { x } else { -x };
        r += if bent ^ (i & 1) == 0 { x } else { -x };
    }
    [l * 0.25, r * 0.25]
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
fn lengths(r: &mut WhiteNoise) -> [usize; LINES] {
    let step = |i: usize| SPREAD.powf(i as f32 / (LINES - 1) as f32);
    let shape: f32 = (0..LINES).map(step).sum();
    std::array::from_fn(|i| {
        let base = TOTAL_S * SR / shape * step(i);
        (base * (1.0 + 0.04 * r.next_sample())) as usize | 1
    })
}

/// Gain and pole of each line's one-pole loss filter, fitted at two points.
fn losses(len: &[usize; LINES]) -> ([f32; LINES], [f32; LINES]) {
    let (mut g, mut a) = ([0.0; LINES], [0.0; LINES]);
    let s = |hz: f32| (PI * hz / SR).sin().powi(2);
    let s1 = s(T60[0].0);
    let s2 = s(T60[1].0);
    for i in 0..LINES {
        let t = len[i] as f32 / SR;
        let (d1, d2) = (60.0 / T60[0].1 * t, 60.0 / T60[1].1 * t);
        let q = 10f32.powf((d2 - d1) / 10.0);
        let k = (q - 1.0) / (s2 - q * s1);
        a[i] = ((k + 2.0) - 2.0 * (k + 1.0).sqrt()) / k;
        g[i] = db(-(d1 - 10.0 * (1.0 + k * s1).log10())) * (1.0 - a[i]);
    }
    (g, a)
}

fn filters() -> [BiquadCoeffs; STAGES] {
    let design = |kind, freq_hz, q| {
        let band = Band {
            sample_rate: SR,
            freq_hz,
            q,
        };
        BiquadCoeffs::design(kind, band)
    };
    std::array::from_fn(|i| match FILTERS.get(i) {
        Some(&(kind, hz, q)) => design(kind, hz * EQ_SCALE, q),
        None => design(TILT.0, TILT.1, TILT.2),
    })
}

/// The power gain of the filters for white noise, from their impulse response.
fn noise_power(coeffs: [BiquadCoeffs; STAGES]) -> f32 {
    let mut stages = coeffs.map(Biquad::new);
    let mut power = 0.0;
    let mut x = 1.0;
    for _ in 0..8192 {
        let mut y = x;
        for b in &mut stages {
            y = b.process(y);
        }
        power += y * y;
        x = 0.0;
    }
    power
}
