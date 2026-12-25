//! The patch fields of unison, the mod slots and the tempo-synced LFOs
//! (PLAN.md 3.7). The order of each enum's variants is its wire value: the
//! index an edit, a lane and the engine's `SetParam` carry. Files write the
//! names. New variants are only appended.

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

use super::is_default;
use crate::ids::synth::MOD_SLOTS;
use crate::note_len::NOTE_LENGTHS;
use crate::timing::Tick;

/// The unison of one oscillator.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnisonSpec {
    /// Detuned copies, 1..=8; 1 is the plain oscillator.
    pub voices: u8,
    /// How far the outermost copies sit from the note, 0..=100 cents.
    pub detune_cents: f32,
}

impl Default for UnisonSpec {
    fn default() -> Self {
        Self {
            voices: 1,
            detune_cents: 15.0,
        }
    }
}

/// What moves a mod slot, or scales it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModSource {
    #[default]
    Off,
    Lfo1,
    Lfo2,
    AmpEnv,
    FilterEnv,
    ModEnv,
    Velocity,
    Key,
}

impl ModSource {
    /// Every variant, by wire value.
    pub const ALL: [Self; 8] = [
        Self::Off,
        Self::Lfo1,
        Self::Lfo2,
        Self::AmpEnv,
        Self::FilterEnv,
        Self::ModEnv,
        Self::Velocity,
        Self::Key,
    ];
}

/// What a mod slot moves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModDest {
    #[default]
    Off,
    Pitch,
    Osc1Pitch,
    Osc2Pitch,
    Osc3Pitch,
    Cutoff,
    Resonance,
    PulseWidth,
    Osc1Level,
    Osc2Level,
    Osc3Level,
    NoiseLevel,
    Volume,
    Pan,
    Lfo1Rate,
    Lfo2Rate,
}

impl ModDest {
    /// What an amount of 1 moves the destination by: semitones for a pitch,
    /// octaves for the cutoff and an LFO's rate, else the destination's own
    /// 0..=1 (the pulse width moves less).
    #[must_use]
    pub const fn full_scale(self) -> f32 {
        match self {
            Self::Pitch | Self::Osc1Pitch | Self::Osc2Pitch | Self::Osc3Pitch => 12.0,
            Self::Cutoff => 5.0,
            Self::PulseWidth => 0.4,
            Self::Lfo1Rate | Self::Lfo2Rate => 4.0,
            _ => 1.0,
        }
    }

    /// Every variant, by wire value.
    pub const ALL: [Self; 16] = [
        Self::Off,
        Self::Pitch,
        Self::Osc1Pitch,
        Self::Osc2Pitch,
        Self::Osc3Pitch,
        Self::Cutoff,
        Self::Resonance,
        Self::PulseWidth,
        Self::Osc1Level,
        Self::Osc2Level,
        Self::Osc3Level,
        Self::NoiseLevel,
        Self::Volume,
        Self::Pan,
        Self::Lfo1Rate,
        Self::Lfo2Rate,
    ];
}

/// The note length of a tempo-synced LFO's cycle (see [`NOTE_LENGTHS`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LfoSync {
    #[default]
    Off,
    N4_1,
    N2_1,
    N1_1,
    N1_2,
    N1_4D,
    N1_4,
    N1_8D,
    N1_4T,
    N1_8,
    N1_16D,
    N1_8T,
    N1_16,
    N1_16T,
    N1_32,
    N1_32T,
}

impl LfoSync {
    /// Every variant, by wire value.
    pub const ALL: [Self; NOTE_LENGTHS.len() + 1] = [
        Self::Off,
        Self::N4_1,
        Self::N2_1,
        Self::N1_1,
        Self::N1_2,
        Self::N1_4D,
        Self::N1_4,
        Self::N1_8D,
        Self::N1_4T,
        Self::N1_8,
        Self::N1_16D,
        Self::N1_8T,
        Self::N1_16,
        Self::N1_16T,
        Self::N1_32,
        Self::N1_32T,
    ];

    /// The length of one cycle, `None` while the sync is off.
    #[must_use]
    pub fn ticks(self) -> Option<Tick> {
        let at = (self as usize).checked_sub(1)?;
        NOTE_LENGTHS.get(at).map(|l| l.1)
    }
}

/// One mod slot: `from` moves `to` by `amount`, scaled by `via`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModSlot {
    pub from: ModSource,
    pub to: ModDest,
    /// -1..=1 of the destination's full scale.
    pub amount: f32,
    /// [`ModSource::Off`] scales by 1.
    pub via: ModSource,
}

/// The mod slots of a patch, by position. A file holds them as a list up to
/// the last slot that is not at its default.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ModSlots(pub [ModSlot; MOD_SLOTS as usize]);

impl Serialize for ModSlots {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let used = self.0.iter().rposition(|s| !is_default(s));
        self.0[..used.map_or(0, |i| i + 1)].serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ModSlots {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let list = Vec::<ModSlot>::deserialize(deserializer)?;
        let mut slots = Self::default();
        let Some(front) = slots.0.get_mut(..list.len()) else {
            return Err(D::Error::custom(format!(
                "{} mod slots, but a patch has {MOD_SLOTS}",
                list.len()
            )));
        };
        front.copy_from_slice(&list);
        Ok(slots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_slots(at: &[usize]) -> ModSlots {
        let mut slots = ModSlots::default();
        for &i in at {
            slots.0[i] = ModSlot {
                from: ModSource::Lfo1,
                to: ModDest::Pan,
                amount: 0.5,
                via: ModSource::Key,
            };
        }
        slots
    }

    #[test]
    fn a_list_round_trips_with_gaps_up_to_the_last_used_slot() {
        for (at, written) in [(&[][..], 0), (&[0], 1), (&[1, 4], 5), (&[7], 8)] {
            let slots = with_slots(at);
            let text = ron::to_string(&slots).unwrap();
            assert_eq!(text.matches("from").count(), written, "{text}");
            assert_eq!(ron::from_str::<ModSlots>(&text).unwrap(), slots);
        }
        assert_eq!(
            ron::from_str::<ModSlots>("[]").unwrap(),
            ModSlots::default()
        );
    }

    #[test]
    fn a_short_list_is_padded_and_a_ninth_slot_is_an_error() {
        let slots: ModSlots = ron::from_str("[(to: Cutoff)]").unwrap();
        assert_eq!(slots.0[0].to, ModDest::Cutoff);
        assert_eq!(slots.0[1..], [ModSlot::default(); 7]);
        let nine = format!("[{}]", "(),".repeat(9));
        let error = ron::from_str::<ModSlots>(&nine).unwrap_err().to_string();
        assert!(error.contains("9 mod slots"), "{error}");
    }

    #[test]
    fn the_wire_values_are_pinned() {
        assert!(
            ModSource::ALL
                .iter()
                .enumerate()
                .all(|(i, v)| *v as usize == i)
        );
        assert!(
            ModDest::ALL
                .iter()
                .enumerate()
                .all(|(i, v)| *v as usize == i)
        );
        assert!(
            LfoSync::ALL
                .iter()
                .enumerate()
                .all(|(i, v)| *v as usize == i)
        );
        assert_eq!(
            format!("{:?}", ModSource::ALL),
            "[Off, Lfo1, Lfo2, AmpEnv, FilterEnv, ModEnv, Velocity, Key]"
        );
        assert_eq!(
            format!("{:?}", ModDest::ALL),
            "[Off, Pitch, Osc1Pitch, Osc2Pitch, Osc3Pitch, Cutoff, Resonance, PulseWidth, \
             Osc1Level, Osc2Level, Osc3Level, NoiseLevel, Volume, Pan, Lfo1Rate, Lfo2Rate]"
        );
        // Each name says its length.
        for (sync, (label, ticks)) in LfoSync::ALL[1..].iter().zip(NOTE_LENGTHS) {
            assert_eq!(format!("{sync:?}"), format!("N{}", label.replace('/', "_")));
            assert_eq!(sync.ticks(), Some(ticks));
        }
        assert_eq!(LfoSync::Off.ticks(), None);
    }
}
