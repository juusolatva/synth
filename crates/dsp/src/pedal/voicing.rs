//! Every number of the four pedals, chosen by ear: the filters, the clippers
//! and how each follows Drive.
//!
//! **Knob.** `knob = drive_db / 30`, so the Drive range of 0 to 36 dB is a knob
//! of 0 to 1.2. The sounds were chosen at a knob of 0.12 (3.6 dB) and 0.9
//! (27 dB); above that the gain curves go on, which puts 7 to 11 dB more into
//! the clippers at the top than at 0.9. The curves that shape the tone stop at
//! a knob of 1, so that no corner or cut runs off.
//!
//! **Output.** Each pedal's level is set so that a saw at the app's own level
//! comes out about as loud as through the tanh Drive at 12 dB.
//!
//! **Level in.** The sounds were chosen with a guitar at -20 dBFS RMS going in. A
//! synth patch of this app as it comes is about 8 dB quieter (the factory leads
//! hold a note at about -29 dBFS, a chord at -25 to -29), so the wet path
//! raises its input by [`INPUT_GAIN`] first. The dry path is not touched.

use super::shaper::Curve;
use super::{AmpKind, PedalKind};
use crate::biquad::{Band, BiquadCoeffs, BiquadKind};
use crate::coeff::limit;

/// +8 dB: from a patch at -28 dBFS RMS to the -20 dBFS the numbers were chosen
/// at.
pub(super) const INPUT_GAIN: f32 = 2.511_886_4;
/// The Drive that turns the knob to 1.
const KNOB_DB: f32 = 30.0;
/// The top of the Drive range.
const MAX_DRIVE_DB: f32 = 36.0;
/// Corner of the DC blocker at the end.
pub(super) const DC_HZ: f32 = 20.0;

/// Fuzz: where the two halves clip. Unequal for even harmonics.
pub(super) const FUZZ_TOP: f64 = 1.0;
pub(super) const FUZZ_BOTTOM: f64 = 0.6;
/// Soft: how far the negative half bends compared with the positive.
pub(super) const SOFT_NEG_KNEE: f64 = 0.7;
/// Hard: half the width of the quadratic knee around the clip level 1.
pub(super) const HARD_KNEE: f64 = 0.15;

/// The most filters between two of the clippers.
pub(super) const STACK: usize = 4;
/// Filters before the first stage, between the stages and after the second.
pub(super) const STACKS: usize = 3;

/// One biquad.
#[derive(Debug, Clone, Copy)]
pub(super) enum Filter {
    HighPass { hz: f32 },
    LowPass { hz: f32 },
    Peak { hz: f32, db: f32, q: f32 },
    LowShelf { hz: f32, db: f32 },
    HighShelf { hz: f32, db: f32 },
}

/// The Q of every filter that is not a peak.
const Q: f32 = 0.707;

impl Filter {
    pub(super) fn design(self, sample_rate: f32) -> BiquadCoeffs {
        let (kind, freq_hz, q) = match self {
            Self::HighPass { hz } => (BiquadKind::HighPass, hz, Q),
            Self::LowPass { hz } => (BiquadKind::LowPass, hz, Q),
            Self::Peak { hz, db, q } => (BiquadKind::Peaking { gain_db: db }, hz, q),
            Self::LowShelf { hz, db } => (BiquadKind::LowShelf { gain_db: db }, hz, Q),
            Self::HighShelf { hz, db } => (BiquadKind::HighShelf { gain_db: db }, hz, Q),
        };
        let band = Band {
            sample_rate,
            freq_hz,
            q,
        };
        BiquadCoeffs::design(kind, band)
    }
}

/// The filters of one place in the chain, in order.
#[derive(Debug, Clone, Copy)]
pub(super) struct Stack {
    pub filters: [Filter; STACK],
    pub len: usize,
}

/// Gain, bias, then a curve.
#[derive(Debug, Clone, Copy)]
pub(super) struct Clip {
    pub curve: Curve,
    pub gain_db: f32,
    pub bias: f32,
}

/// The first nonlinearity.
#[derive(Debug, Clone, Copy)]
pub(super) enum First {
    Clip(Clip),
    /// Full-wave rectifier with a little of the signal left, which doubles
    /// the frequency of a single note.
    Rectify,
}

/// A pedal at one setting of its knob: filters, a first stage, filters, maybe
/// a second clipper, filters.
#[derive(Debug, Clone, Copy)]
pub(super) struct Voicing {
    pub stacks: [Stack; STACKS],
    pub first: First,
    pub second: Option<Clip>,
    /// How much of the unfiltered input is added after the first stage.
    pub clean: f32,
    /// Gain on the wet output, in dB.
    pub level_db: f32,
}

/// Where the Drive stands on the pedal.
#[derive(Debug, Clone, Copy)]
struct Knob {
    /// For the gains, 0 to 1.2.
    turn: f32,
    /// For the curves that shape the tone, which stop at 1.
    tone: f32,
}

impl Knob {
    /// Anything that is not finite counts as 0 dB.
    fn of(drive_db: f32) -> Self {
        let turn = limit(drive_db, 0.0, MAX_DRIVE_DB) / KNOB_DB;
        Self {
            turn,
            tone: turn.min(1.0),
        }
    }

    /// A clipper's gain: a line from its value at knob 0 to that at knob 1,
    /// and on beyond.
    fn gain_db(self, [at_0, at_1]: [f32; 2]) -> f32 {
        at_0 + (at_1 - at_0) * self.turn
    }
}

fn stack<const N: usize>(filters: [Filter; N]) -> Stack {
    Stack::of(&filters)
}

impl Stack {
    /// At most [`STACK`] filters.
    pub(super) fn of(filters: &[Filter]) -> Self {
        let len = filters.len();
        let mut all = [Filter::LowPass { hz: 1000.0 }; STACK];
        all[..len].copy_from_slice(filters);
        Self { filters: all, len }
    }
}

/// What a chain plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Voice {
    Pedal(PedalKind),
    Amp(AmpKind),
}

impl Voice {
    /// The chain with the Drive at `drive_db`, which an amp does not have.
    pub(super) fn voicing(self, drive_db: f32) -> Voicing {
        match self {
            Self::Pedal(kind) => kind.voicing(drive_db),
            Self::Amp(kind) => kind.voicing(),
        }
    }
}

impl PedalKind {
    /// The pedal with its Drive at `drive_db`.
    pub(super) fn voicing(self, drive_db: f32) -> Voicing {
        let knob = Knob::of(drive_db);
        match self {
            Self::Overdrive => overdrive(knob),
            Self::Distortion => distortion(knob),
            Self::Fuzz => fuzz(knob),
            Self::OctaveFuzz => octave_fuzz(knob),
        }
    }
}

use Filter::{HighPass, HighShelf, LowPass, LowShelf, Peak};

fn overdrive(knob: Knob) -> Voicing {
    let tone = knob.tone;
    Voicing {
        stacks: [
            stack([
                HighPass { hz: 320.0 },
                Peak {
                    hz: 800.0,
                    db: 8.0,
                    q: 0.7,
                },
            ]),
            stack([
                HighPass { hz: 220.0 },
                Peak {
                    hz: 850.0,
                    db: 9.0 - 4.0 * tone,
                    q: 0.8,
                },
                // The tone opens with Drive, so the knob is heard.
                LowPass {
                    hz: 2400.0 + 3000.0 * tone,
                },
            ]),
            stack([]),
        ],
        first: First::Clip(Clip {
            curve: Curve::Soft,
            gain_db: knob.gain_db([14.0, 36.0]),
            bias: 0.0,
        }),
        second: None,
        // A little of the untouched signal keeps the pick attack.
        clean: 0.5 * (1.0 - tone),
        level_db: -13.6,
    }
}

fn distortion(knob: Knob) -> Voicing {
    let tone = knob.tone;
    Voicing {
        stacks: [
            stack([HighPass { hz: 160.0 }]),
            stack([HighPass { hz: 120.0 }]),
            stack([
                LowShelf { hz: 160.0, db: 7.0 },
                Peak {
                    hz: 650.0,
                    db: -6.0 - 11.0 * tone,
                    q: 0.7,
                },
                HighShelf {
                    hz: 2400.0,
                    db: 7.0 + 4.0 * tone,
                },
                LowPass { hz: 9000.0 },
            ]),
        ],
        first: First::Clip(Clip {
            curve: Curve::Soft,
            gain_db: knob.gain_db([20.0, 40.0]),
            bias: 0.0,
        }),
        second: Some(Clip {
            curve: Curve::Hard,
            gain_db: knob.gain_db([8.0, 24.0]),
            bias: 0.0,
        }),
        clean: 0.0,
        level_db: -17.7,
    }
}

/// The knob moves the gain, the bias, the gate and the tone together. The gate
/// grows about as fast as the gain above 0.9, so it cuts no more of a note
/// there.
fn fuzz(knob: Knob) -> Voicing {
    let Knob { turn, tone } = knob;
    Voicing {
        stacks: [
            stack([LowShelf { hz: 200.0, db: 4.0 }]),
            stack([HighPass { hz: 40.0 }]),
            stack([
                LowShelf {
                    hz: 220.0,
                    db: 5.0 + 6.0 * tone,
                },
                Peak {
                    hz: 350.0,
                    db: 5.0 * tone,
                    q: 0.8,
                },
                LowPass {
                    hz: 4200.0 - 3000.0 * tone,
                },
                LowPass {
                    hz: 6000.0 - 3200.0 * tone,
                },
            ]),
        ],
        first: First::Clip(Clip {
            curve: Curve::Fuzz {
                gap: 0.02 + 1.7 * turn * turn,
            },
            gain_db: knob.gain_db([26.0, 44.0]),
            bias: 0.05 + 0.4 * turn,
        }),
        second: Some(Clip {
            curve: Curve::Soft,
            gain_db: knob.gain_db([-2.0, 16.0]),
            bias: 0.0,
        }),
        clean: 0.0,
        // The boosts of the bass grow with the knob; most of that is taken
        // back.
        level_db: -18.3 - 6.0 * tone,
    }
}

fn octave_fuzz(knob: Knob) -> Voicing {
    Voicing {
        stacks: [
            stack([LowPass { hz: 500.0 }, LowPass { hz: 600.0 }]),
            stack([HighPass { hz: 180.0 }]),
            stack([
                Peak {
                    hz: 1100.0,
                    db: 6.0,
                    q: 0.7,
                },
                HighShelf {
                    hz: 2500.0,
                    db: 5.0,
                },
                LowPass { hz: 5500.0 },
            ]),
        ],
        first: First::Rectify,
        second: Some(Clip {
            curve: Curve::Fuzz { gap: 0.12 },
            gain_db: knob.gain_db([13.0, 36.0]),
            bias: 0.05,
        }),
        clean: 0.0,
        level_db: -17.1,
    }
}
