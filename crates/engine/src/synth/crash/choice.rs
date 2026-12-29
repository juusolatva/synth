//! Which buffers a hit plays, and how loud: one strength, or a crossfade of
//! two, so that the level follows the velocity without steps.

use dsp::crash::{Strength, Variation};

use crate::crash::{CrashBank, slot_of};

/// How much of the level under its own strength a buffer is turned down, in dB
/// per dB, the buffer being softer already in timbre.
const SLOPE: f32 = 0.8;
/// The same for a buffer standing in for one that is not ready.
const STAND_IN_SLOPE: f32 = 1.1;
/// How alike the two buffers of a crossfade are (their correlation over the
/// first second), which sets how much their sum gains.
pub(super) const HARD_MEDIUM: f32 = 0.40;
pub(super) const MEDIUM_SOFT: f32 = 0.32;

/// Up to two buffers of a bank and their gains. A single one is named twice,
/// with no gain the second time.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Sound {
    pub(super) slots: [u8; 2],
    pub(super) gains: [f32; 2],
}

impl Sound {
    fn alone(strength: Strength, variation: Variation, gain: f32) -> Self {
        let slot = slot_of(strength, variation) as u8;
        Self {
            slots: [slot; 2],
            gains: [gain, 0.0],
        }
    }

    pub(super) fn scaled(mut self, by: f32) -> Self {
        self.gains = self.gains.map(|g| g * by);
        self
    }
}

/// A crossfade between two strengths, `w` of the upper one.
#[derive(Debug, Clone, Copy)]
struct Pair {
    upper: Strength,
    lower: Strength,
    w: f32,
    correlation: f32,
}

/// What a level asks for.
enum Wanted {
    One(Strength),
    Two(Pair),
}

fn wanted(level: f32) -> Wanted {
    // 4 dB wide, half way between the two strengths
    let pair = |upper, lower: Strength, correlation| {
        let w = (level - lower.level_db()) / 4.0;
        Wanted::Two(Pair {
            upper,
            lower,
            w,
            correlation,
        })
    };
    if level >= -4.0 {
        Wanted::One(Strength::Hard)
    } else if level > -8.0 {
        pair(Strength::Hard, Strength::Medium, HARD_MEDIUM)
    } else if level >= -12.0 {
        Wanted::One(Strength::Medium)
    } else if level > -16.0 {
        pair(Strength::Medium, Strength::Soft, MEDIUM_SOFT)
    } else {
        Wanted::One(Strength::Soft)
    }
}

/// The index in [`Strength::ALL`] of the strength nearest to `level`, the
/// louder one half way.
pub(super) fn nearest(level: f32) -> usize {
    if level >= -4.0 {
        0
    } else if level >= -12.0 {
        1
    } else {
        2
    }
}

fn gain_for(level: f32, strength: Strength, slope: f32) -> f32 {
    dsp::db::db_to_gain(slope * (level - strength.level_db()))
}

/// The variation `step` after `v`.
fn after(v: Variation, step: usize) -> Variation {
    Variation::new(v.index() + step)
}

fn is_ready(bank: &CrashBank, strength: Strength, variation: Variation) -> bool {
    bank.slot(slot_of(strength, variation)).is_some()
}

/// What a hit at `level` dB under a hard one plays with the buffers that are
/// ready, `variation` first. `None` if none is.
pub(super) fn choose(bank: &CrashBank, level: f32, variation: Variation) -> Option<Sound> {
    let sound = match wanted(level) {
        Wanted::One(s) => is_ready(bank, s, variation)
            .then(|| Sound::alone(s, variation, gain_for(level, s, SLOPE))),
        Wanted::Two(pair) => crossfade(bank, level, variation, pair),
    };
    sound.or_else(|| stand_in(bank, level, variation))
}

/// Both strengths of `pair`, from one variation that has both.
fn crossfade(bank: &CrashBank, level: f32, variation: Variation, pair: Pair) -> Option<Sound> {
    let Pair {
        upper,
        lower,
        w,
        correlation,
    } = pair;
    let v = (0..Variation::COUNT)
        .map(|k| after(variation, k))
        .find(|&v| is_ready(bank, upper, v) && is_ready(bank, lower, v))?;
    let sum = (1.0 + 2.0 * correlation * (w * (1.0 - w)).sqrt()).sqrt();
    Some(Sound {
        slots: [slot_of(upper, v) as u8, slot_of(lower, v) as u8],
        gains: [
            gain_for(level, upper, SLOPE) * w.sqrt() / sum,
            gain_for(level, lower, SLOPE) * (1.0 - w).sqrt() / sum,
        ],
    })
}

/// The ready buffer of the strength nearest to `level`, playing alone.
fn stand_in(bank: &CrashBank, level: f32, variation: Variation) -> Option<Sound> {
    let ready = |s: Strength| {
        let mut variations = (0..Variation::COUNT).map(|k| after(variation, k));
        variations.find(|&v| is_ready(bank, s, v)).map(|v| (s, v))
    };
    let far = |s: Strength| (level - s.level_db()).abs();
    Strength::ALL
        .into_iter()
        .filter_map(ready)
        .min_by(|&(a, _), &(b, _)| far(a).total_cmp(&far(b)))
        .map(|(s, v)| Sound::alone(s, v, gain_for(level, s, STAND_IN_SLOPE)))
}
