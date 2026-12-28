//! The mod slots of a patch (PLAN.md 3.6): which are in use, and what they add
//! to one voice at a control tick. The fixed routings are not slots.

use project::patch::{ModDest, ModSlot, ModSlots, ModSource};

use super::modulation::Tick;
use super::patch::OSCS;
use super::sources::SOURCES;

const PITCH_SEMIS: f32 = ModDest::Pitch.full_scale();
const CUTOFF_OCT: f32 = ModDest::Cutoff.full_scale();
const PULSE_WIDTH: f32 = ModDest::PulseWidth.full_scale();
const RATE_OCT: f32 = ModDest::Lfo1Rate.full_scale();

/// The slots that are wired up, packed to the front.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Matrix {
    slots: [ModSlot; 8],
    len: usize,
    /// Which sources' levels a slot moves.
    levels: [bool; SOURCES],
}

impl Matrix {
    /// A slot is in use when it has a source and a destination, whatever its
    /// amount: a lane on the amount may start at 0. One that moves the level of
    /// an oscillator past the sound's `osc_count` does nothing: it would bring
    /// in a wave that cannot be seen or edited.
    ///
    /// Kept apart from its caller: inlined there, it made every voice 1 to 2 %
    /// slower, although it only runs when a patch changes.
    #[inline(never)]
    pub(super) fn new(mods: &ModSlots, osc_count: u8) -> Self {
        let mut matrix = Self::default();
        let missing =
            |to| level_of(to).is_some_and(|k| (usize::from(osc_count)..OSCS).contains(&k));
        let wired =
            |s: &&ModSlot| s.from != ModSource::Off && s.to != ModDest::Off && !missing(s.to);
        for slot in mods.0.iter().filter(wired) {
            matrix.slots[matrix.len] = *slot;
            matrix.len += 1;
            if let Some(k) = level_of(slot.to) {
                matrix.levels[k] = true;
            }
        }
        matrix
    }

    pub(super) fn in_use(&self) -> bool {
        self.len > 0
    }

    pub(super) fn moves_level(&self, k: usize) -> bool {
        self.levels[k]
    }

    /// `amount * from * via`, summed per destination. `sources` is by
    /// [`ModSource`], with 1 for `Off`.
    fn sums(&self, sources: &[f32; ModSource::ALL.len()]) -> [f32; ModDest::ALL.len()] {
        let mut sums = [0.0; ModDest::ALL.len()];
        for s in &self.slots[..self.len] {
            sums[s.to as usize] += s.amount * sources[s.from as usize] * sources[s.via as usize];
        }
        sums
    }
}

/// The source whose level `to` is.
fn level_of(to: ModDest) -> Option<usize> {
    let k = (to as usize).checked_sub(ModDest::Osc1Level as usize)?;
    (k < SOURCES).then_some(k)
}

/// A value that moves linearly from one control tick to the next.
#[derive(Debug, Clone, Copy)]
struct Glide {
    now: f32,
    target: f32,
    step: f32,
}

impl Glide {
    const fn at(value: f32) -> Self {
        Self {
            now: value,
            target: value,
            step: 0.0,
        }
    }

    /// Heads for `target` over `span` frames, from the last tick's target.
    fn aim(&mut self, target: f32, span: usize) {
        self.now = self.target;
        self.target = target;
        self.step = (target - self.now) / span as f32;
    }
}

/// The ramped values: a level per source, then the left and right gain.
const RAMPS: usize = SOURCES + 2;
const NEUTRAL: [f32; RAMPS] = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0];

/// What the mod slots add to one voice. Kept on the voice, because pitch and
/// pulse width are also worked out between control ticks. The default changes
/// nothing.
#[derive(Debug, Clone, Copy)]
pub(super) struct ModBus {
    /// Semitones per oscillator.
    pub(super) pitch: [f32; OSCS],
    /// Semitones of the whole note, without any one oscillator's own.
    pub(super) all_pitch: f32,
    pub(super) cutoff_oct: f32,
    pub(super) resonance: f32,
    pub(super) pulse_width: f32,
    /// Octaves of each LFO's rate.
    pub(super) rate_oct: [f32; 2],
    ramps: [Glide; RAMPS],
    /// A slot is in use, or a ramp has not got back to neutral.
    live: bool,
}

impl Default for ModBus {
    fn default() -> Self {
        Self {
            pitch: [0.0; OSCS],
            all_pitch: 0.0,
            cutoff_oct: 0.0,
            resonance: 0.0,
            pulse_width: 0.0,
            rate_oct: [0.0; 2],
            ramps: NEUTRAL.map(Glide::at),
            live: false,
        }
    }
}

impl ModBus {
    pub(super) fn is_live(&self) -> bool {
        self.live
    }

    /// The control tick. With no slot in use this zeroes the stepped values
    /// and ramps the others to neutral. A fresh note has nothing to ramp
    /// from: it starts at this tick's values.
    pub(super) fn update(
        &mut self,
        matrix: &Matrix,
        sources: &[f32; ModSource::ALL.len()],
        tick: Tick,
    ) {
        let sums = matrix.sums(sources);
        let sum = |to: ModDest| sums[to as usize];
        let all = sum(ModDest::Pitch);
        self.pitch = [ModDest::Osc1Pitch, ModDest::Osc2Pitch, ModDest::Osc3Pitch]
            .map(|to| (all + sum(to)) * PITCH_SEMIS);
        self.all_pitch = all * PITCH_SEMIS;
        self.cutoff_oct = sum(ModDest::Cutoff) * CUTOFF_OCT;
        self.resonance = sum(ModDest::Resonance);
        self.pulse_width = sum(ModDest::PulseWidth) * PULSE_WIDTH;
        self.rate_oct = [ModDest::Lfo1Rate, ModDest::Lfo2Rate].map(|to| sum(to) * RATE_OCT);
        let volume = (1.0 + sum(ModDest::Volume)).clamp(0.0, 2.0);
        let pan = sum(ModDest::Pan).clamp(-1.0, 1.0);
        let targets = [
            sum(ModDest::Osc1Level),
            sum(ModDest::Osc2Level),
            sum(ModDest::Osc3Level),
            sum(ModDest::NoiseLevel),
            volume * (1.0 - pan).min(1.0),
            volume * (1.0 + pan).min(1.0),
        ];
        for (ramp, target) in self.ramps.iter_mut().zip(targets) {
            if tick.fresh {
                *ramp = Glide::at(target);
            } else {
                ramp.aim(target, tick.span);
            }
        }
        let back = self.ramps.iter().zip(NEUTRAL).all(|(r, n)| r.now == n);
        self.live = matrix.in_use() || !back;
    }

    #[inline]
    pub(super) fn step(&mut self) {
        for ramp in &mut self.ramps {
            ramp.now += ramp.step;
        }
    }

    /// What is added to the level of source `k` at the current frame.
    #[inline]
    pub(super) fn level(&self, k: usize) -> f32 {
        self.ramps[k].now
    }

    /// Whether the level of source `k` is still being moved.
    pub(super) fn holds_level(&self, k: usize) -> bool {
        self.ramps[k].now != 0.0 || self.ramps[k].target != 0.0
    }

    #[inline]
    pub(super) fn gains(&self) -> [f32; 2] {
        [self.ramps[SOURCES].now, self.ramps[SOURCES + 1].now]
    }
}
