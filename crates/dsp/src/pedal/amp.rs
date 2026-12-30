//! The amps of the cabinet effect (PLAN.md 5.3): tone filters and a gentle
//! output stage in front of the speaker, chosen by ear. Each is a chain like a
//! pedal's, between the same resamplers, but nothing in it moves.
//!
//! **Level in.** Like the pedals, an amp raises its input by the same 8 dB, so
//! that a synth sound as it comes meets it at the level its numbers were
//! chosen at. What a pedal sends on is hotter than that and drives the amp
//! harder; the pedal's Output turns it down.

use super::shaper::Curve;
use super::voicing::Filter::{HighPass, HighShelf, LowShelf, Peak};
use super::voicing::{Clip, Filter, First, Stack, Voice, Voicing};
use super::{MAX_RUN, Path, chain};
use crate::oversample::Stereo;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmpKind {
    Clean,
    Crunch,
    Modern,
}

impl AmpKind {
    pub const ALL: [Self; 3] = [Self::Clean, Self::Crunch, Self::Modern];

    pub(super) fn voicing(self) -> Voicing {
        match self {
            Self::Clean => CLEAN.voicing(),
            Self::Crunch => CRUNCH.voicing(),
            Self::Modern => MODERN.voicing(),
        }
    }
}

/// A stereo amp. Building one does not allocate.
#[derive(Debug, Clone)]
pub struct Amp {
    kind: AmpKind,
    pub(super) path: Path,
}

impl Amp {
    #[must_use]
    pub fn new(kind: AmpKind, sample_rate: f32) -> Self {
        Self {
            kind,
            path: Path::new(Voice::Amp(kind), sample_rate),
        }
    }

    #[must_use]
    pub fn kind(&self) -> AmpKind {
        self.kind
    }

    /// The next sample of each channel. Anything that is not finite counts as 0.
    #[inline]
    pub fn process(&mut self, x: Stereo) -> Stereo {
        self.path.chain.control(0.0);
        let high = self.path.raise(x);
        self.path.shape(high)
    }

    /// [`Amp::process`] for a run of samples in place, the same bit for bit and
    /// faster.
    pub fn process_run(&mut self, run: &mut [Stereo]) {
        let mut high = [[0.0; 2]; chain::LONGEST];
        for run in run.chunks_mut(MAX_RUN) {
            if !self.path.chain.is_steady(0.0) {
                run.iter_mut().for_each(|x| *x = self.process(*x));
                continue;
            }
            let high = &mut high[..run.len() * self.path.ratio];
            self.path.raise_run(run, high);
            self.path.shape_run(high, run);
        }
    }

    pub fn reset(&mut self) {
        self.path.reset();
    }
}

/// The gain into a soft clipper and its bias.
#[derive(Debug, Clone, Copy)]
struct Soft {
    gain_db: f32,
    bias: f32,
}

impl Soft {
    fn clip(self) -> Clip {
        Clip {
            curve: Curve::Soft,
            gain_db: self.gain_db,
            bias: self.bias,
        }
    }
}

const fn soft(gain_db: f32, bias: f32) -> Soft {
    Soft { gain_db, bias }
}

/// One amp: filters, a clipper, filters and maybe a second clipper.
struct Recipe {
    before: &'static [Filter],
    first: Soft,
    between: &'static [Filter],
    second: Option<Soft>,
    /// Set so that low saws at the app's own level come out of the cabinet
    /// about as loud as with no amp.
    level_db: f32,
}

impl Recipe {
    fn voicing(&self) -> Voicing {
        Voicing {
            stacks: [self.before, self.between, &[]].map(Stack::of),
            first: First::Clip(self.first.clip()),
            second: self.second.map(Soft::clip),
            clean: 0.0,
            level_db: self.level_db,
        }
    }
}

const CLEAN: Recipe = Recipe {
    before: &[
        LowShelf { hz: 120.0, db: 4.0 },
        Peak {
            hz: 500.0,
            db: -10.0,
            q: 0.6,
        },
        HighShelf {
            hz: 2600.0,
            db: 8.0,
        },
        Peak {
            hz: 4500.0,
            db: 4.0,
            q: 1.0,
        },
    ],
    first: soft(0.0, 0.0),
    between: &[],
    second: None,
    level_db: -7.0,
};

const CRUNCH: Recipe = Recipe {
    before: &[
        HighPass { hz: 150.0 },
        Peak {
            hz: 800.0,
            db: 7.0,
            q: 0.7,
        },
    ],
    first: soft(9.0, 0.15),
    between: &[
        Peak {
            hz: 1000.0,
            db: 4.0,
            q: 0.8,
        },
        Peak {
            hz: 2900.0,
            db: 8.0,
            q: 1.1,
        },
        LowShelf {
            hz: 150.0,
            db: -5.0,
        },
    ],
    second: Some(soft(2.0, 0.0)),
    level_db: -15.0,
};

const MODERN: Recipe = Recipe {
    before: &[HighPass { hz: 85.0 }],
    first: soft(7.0, 0.0),
    between: &[
        LowShelf {
            hz: 130.0,
            db: 11.0,
        },
        Peak {
            hz: 600.0,
            db: -13.0,
            q: 0.7,
        },
        Peak {
            hz: 2000.0,
            db: 3.0,
            q: 1.0,
        },
        HighShelf {
            hz: 3800.0,
            db: 6.0,
        },
    ],
    second: Some(soft(0.0, 0.0)),
    level_db: -13.0,
};
