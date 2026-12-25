//! How little of each pedal's output is not a harmonic of a sine put in.
//!
//! Two things are measured: one clipper between the resamplers, at the most
//! gain a pedal gives its curve, and every whole pedal at the least, a high and
//! the top Drive. The whole pedals are far worse than a single clipper where a
//! second clipper follows the first (Distortion, Fuzz): it squares up the edges
//! the first one made again, at the high rate, so their limits are lower
//! (PLAN.md 5.3). The amps clip gently and keep far lower limits.

use super::*;
use crate::pedal::adaa::Adaa;

const WARM: usize = 16_384;
const WINDOW: usize = 4096;
/// The input sine's amplitude.
const AMP: f64 = 0.5;
const TOP_HZ: f64 = 20_000.0;

/// The odd prime bin at or above the one nearest to `hz`, so that no alias
/// falls on a harmonic.
fn bin_for(rate: f32, hz: f64) -> usize {
    let near = (hz * WINDOW as f64 / f64::from(rate)).round() as usize | 1;
    (near..)
        .step_by(2)
        .find(|b| {
            (3..)
                .step_by(2)
                .take_while(|d| d * d <= *b)
                .all(|d| b % d != 0)
        })
        .expect("there is a prime")
}

/// A sine to measure the aliases of.
#[derive(Clone, Copy)]
struct Probe {
    rate: f32,
    bin: usize,
}

impl Probe {
    fn new(rate: f32, hz: f64) -> Self {
        Self {
            rate,
            bin: bin_for(rate, hz),
        }
    }

    /// The energy off the harmonics of the input relative to the whole, both
    /// below [`TOP_HZ`], in dB. By a plain DFT.
    fn alias_db(self, mut pedal: impl FnMut(f32) -> f32) -> f64 {
        let samples: Vec<f32> = (0..WARM + WINDOW)
            .map(|i| {
                let phase = TAU * self.bin as f64 * (i % WINDOW) as f64 / WINDOW as f64;
                pedal((AMP * phase.sin()) as f32)
            })
            .skip(WARM)
            .collect();
        let bins = (TOP_HZ * WINDOW as f64 / f64::from(self.rate)) as usize;
        let (mut total, mut alias) = (0.0f64, 0.0f64);
        for k in 1..bins.min(WINDOW / 2) {
            let (step_s, step_c) = (TAU * k as f64 / WINDOW as f64).sin_cos();
            let (mut s, mut c) = (0.0f64, 1.0f64);
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for &x in &samples {
                re += f64::from(x) * c;
                im -= f64::from(x) * s;
                (s, c) = (s * step_c + c * step_s, c * step_c - s * step_s);
            }
            let power = re * re + im * im;
            total += power;
            if k % self.bin != 0 {
                alias += power;
            }
        }
        10.0 * (alias / total).log10()
    }

    /// One antialiased clipper between the resamplers.
    fn clipper(self, clip: Clipper) -> f64 {
        let factor = Factor::of(self.rate);
        let (mut up, mut down) = (Upsampler::new(factor), Decimator::new(factor));
        let mut adaa = Adaa::default();
        adaa.settle(clip.bias, clip.curve);
        self.alias_db(|x| {
            let high = up.process(x);
            let mut out = Frame::default();
            for (o, v) in out.iter_mut().zip(high).take(factor.ratio()) {
                let y = adaa.process(clip.gain * f64::from(v), clip.bias, clip.curve);
                *o = (y - clip.curve.value(clip.bias)) as f32;
            }
            down.process(out)
        })
    }

    fn pedal(self, kind: PedalKind, drive_db: f32) -> f64 {
        let mut pedal = Pedal::new(kind, self.rate);
        self.alias_db(|x| pedal.process(x, drive_db).wet)
    }

    fn amp(self, kind: AmpKind) -> f64 {
        let mut amp = Amp::new(kind, self.rate);
        self.alias_db(|x| amp.process(x))
    }

    fn naive_amp(self, kind: AmpKind) -> f64 {
        let mut amp = Amp::new(kind, self.rate);
        amp.path.chain.naive = true;
        self.alias_db(|x| amp.process(x))
    }

    fn naive_pedal(self, kind: PedalKind, drive_db: f32) -> f64 {
        let mut pedal = Pedal::new(kind, self.rate);
        pedal.path.chain.naive = true;
        self.alias_db(|x| pedal.process(x, drive_db).wet)
    }
}

/// A curve with the gain into it.
#[derive(Debug, Clone, Copy)]
struct Clipper {
    curve: Curve,
    gain: f64,
    bias: f64,
}

/// Each curve at the most gain a pedal gives it, the input's raise included:
/// 52 dB into the soft one, 48 into the hard one, the fuzz at its top.
const CLIPPERS: [Clipper; 4] = [
    Clipper {
        curve: Curve::Soft,
        gain: 398.1,
        bias: 0.0,
    },
    Clipper {
        curve: Curve::Hard,
        gain: 251.2,
        bias: 0.0,
    },
    Clipper {
        curve: Curve::Fuzz { gap: 2.468 },
        gain: 602.6,
        bias: 0.53,
    },
    Clipper {
        curve: Curve::Fuzz { gap: 0.12 },
        gain: 271.2,
        bias: 0.05,
    },
];

/// Frequencies of the input, each with the most a single clipper's aliases may
/// be, in dB below its whole output.
const CLIPPER_LIMITS: [(f64, f64); 3] = [(1245.0, -47.0), (2489.0, -44.0), (4978.0, -40.0)];

/// The Drives measured: the two the sounds were chosen at, and the top.
const DRIVES: [f32; 3] = [3.6, 27.0, 36.0];

/// The probes of a whole pedal and the limit of each at each of [`DRIVES`].
struct Limits {
    kind: PedalKind,
    hz: [f64; 3],
    db: [[f64; 3]; 3],
}

const LIMITS: [Limits; 4] = [
    Limits {
        kind: PedalKind::Overdrive,
        hz: [1245.0, 2489.0, 4978.0],
        db: [
            [-100.0, -100.0, -75.0],
            [-74.0, -67.0, -59.0],
            [-69.0, -64.0, -57.0],
        ],
    },
    Limits {
        kind: PedalKind::Distortion,
        hz: [1245.0, 2489.0, 4978.0],
        db: [
            [-55.0, -45.0, -40.0],
            [-36.0, -37.0, -37.0],
            [-35.0, -36.0, -37.0],
        ],
    },
    // Its low-passes take a high note's own harmonics away but not what folds
    // below them, so the figure is poor at 4978 Hz.
    Limits {
        kind: PedalKind::Fuzz,
        hz: [1245.0, 2489.0, 4978.0],
        db: [
            [-62.0, -53.0, -41.0],
            [-44.0, -36.0, -12.0],
            [-40.0, -31.0, -9.0],
        ],
    },
    // Lower notes: the low-pass before the rectifier leaves nothing of the
    // higher ones.
    Limits {
        kind: PedalKind::OctaveFuzz,
        hz: [220.0, 440.0, 880.0],
        db: [
            [-90.0, -87.0, -80.0],
            [-79.0, -80.0, -77.0],
            [-72.0, -70.0, -73.0],
        ],
    },
];

fn check_clippers(rate: f32) {
    for (hz, limit_db) in CLIPPER_LIMITS {
        for clip in CLIPPERS {
            let got = Probe::new(rate, hz).clipper(clip);
            assert!(got <= limit_db, "{clip:?} {hz} Hz at {rate}: {got:.1} dB");
        }
    }
}

fn check_pedal(rate: f32, limits: &Limits) {
    for (drive, row) in DRIVES.into_iter().zip(limits.db) {
        for (hz, limit_db) in limits.hz.into_iter().zip(row) {
            let got = Probe::new(rate, hz).pedal(limits.kind, drive);
            let what = format!("{:?} at {drive} dB, {hz} Hz at {rate}", limits.kind);
            assert!(got <= limit_db, "{what}: {got:.1} dB");
        }
    }
}

/// Frequencies of the input, each with the most an amp's aliases may be, in
/// dB below its whole output. The input is far hotter than any pedal sends on.
const AMP_LIMITS: [(f64, f64); 3] = [(1245.0, -100.0), (2489.0, -90.0), (4978.0, -78.0)];

fn check_amps(rate: f32) {
    for (hz, limit_db) in AMP_LIMITS {
        for kind in AmpKind::ALL {
            let got = Probe::new(rate, hz).amp(kind);
            assert!(got <= limit_db, "{kind:?} {hz} Hz at {rate}: {got:.1} dB");
        }
    }
}

fn check_alias_limits(rate: f32) {
    check_clippers(rate);
    check_amps(rate);
    for limits in &LIMITS {
        check_pedal(rate, limits);
    }
}

// One test per rate, so that they run side by side.
#[test]
fn alias_limits_at_44100() {
    check_alias_limits(44_100.0);
}

#[test]
fn alias_limits_at_48000() {
    check_alias_limits(48_000.0);
}

#[test]
fn alias_limits_at_96000() {
    check_alias_limits(96_000.0);
}

#[test]
fn alias_limits_at_192000() {
    check_alias_limits(192_000.0);
}

/// The limits at the top Drive need the antialiasing: resampling alone misses
/// every one of them.
#[test]
fn alias_limits_fail_without_adaa() {
    for rate in [48_000.0, 192_000.0] {
        for limits in &LIMITS {
            for (hz, limit_db) in limits.hz.into_iter().zip(limits.db[2]) {
                let got = Probe::new(rate, hz).naive_pedal(limits.kind, DRIVES[2]);
                let what = format!("{:?} {hz} Hz at {rate}", limits.kind);
                assert!(got > limit_db, "{what}: {got:.1} dB");
            }
        }
    }
}

/// The amps' limit on a high note needs the antialiasing too.
#[test]
fn amp_alias_limits_fail_without_adaa() {
    let (hz, limit_db) = AMP_LIMITS[2];
    for rate in [48_000.0, 192_000.0] {
        for kind in AmpKind::ALL {
            let got = Probe::new(rate, hz).naive_amp(kind);
            assert!(got > limit_db, "{kind:?} {hz} Hz at {rate}: {got:.1} dB");
        }
    }
}
