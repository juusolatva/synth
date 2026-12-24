//! Payloads that carry live objects to the audio thread (PLAN.md 2.5).
//!
//! Every swap holds its payload in an `Option` so the audio thread can `take()`
//! it and retire only the empty shell: nothing is dropped on the audio thread.

use project::model::EffectKind;

use super::strip::Strip;
use crate::effects::{Effect, MAX_EFFECT_PARAMS};
use crate::instrument::Instrument;
use crate::synth::SynthPatch;

/// Which strip a command addresses (by slot, not by project id).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripRef {
    Track(u8),
    Return(u8),
    Master,
    /// The channel strip of one instrument on a track. `sub` is the drum pad's
    /// position in the kit, or [`project::ids::SYNTH_SUB`].
    Sub {
        track: u8,
        sub: u8,
    },
}

/// A boxed effect. Compares by identity; not `Clone`.
pub struct EffectBox(pub Box<dyn Effect>);

impl std::fmt::Debug for EffectBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EffectBox(..)")
    }
}

impl PartialEq for EffectBox {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::addr_eq(&raw const *self.0, &raw const *other.0)
    }
}

/// A boxed instrument. Compares by identity; not `Clone`.
pub struct InstrumentBox(pub Box<dyn Instrument>);

impl std::fmt::Debug for InstrumentBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InstrumentBox(..)")
    }
}

impl PartialEq for InstrumentBox {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::addr_eq(&raw const *self.0, &raw const *other.0)
    }
}

/// Installs (or replaces) the strip at `target`.
#[derive(Debug)]
pub struct StripSwap {
    pub target: StripRef,
    pub strip: Option<Box<Strip>>,
}

impl PartialEq for StripSwap {
    fn eq(&self, other: &Self) -> bool {
        let id = |s: &Self| s.strip.as_deref().map(std::ptr::from_ref);
        self.target == other.target && id(self) == id(other)
    }
}

/// Inserts an effect at position `slot` of a strip.
#[derive(Debug, PartialEq)]
pub struct InsertSwap {
    pub strip: StripRef,
    pub slot: u8,
    pub kind: EffectKind,
    pub bypass: bool,
    /// The values the effect was configured with (NaN where it has no such
    /// parameter).
    pub params: [f32; MAX_EFFECT_PARAMS],
    pub effect: Option<EffectBox>,
}

/// Installs (or replaces) the instrument of a track.
#[derive(Debug, PartialEq)]
pub struct InstrumentSwap {
    pub track: u8,
    /// The patch of a synth, for introspection.
    pub patch: Option<SynthPatch>,
    pub instrument: Option<InstrumentBox>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_swaps_compare_by_identity() {
        let a = StripSwap {
            target: StripRef::Master,
            strip: Some(Strip::new(super::super::StripKind::Master, 48_000.0)),
        };
        let b = StripSwap {
            target: StripRef::Master,
            strip: Some(Strip::new(super::super::StripKind::Master, 48_000.0)),
        };
        assert_eq!(a, a);
        assert_ne!(a, b);
    }

    #[test]
    fn boxes_compare_by_identity() {
        let a = EffectBox(crate::effects::create(EffectKind::Eq, 48_000.0));
        let b = EffectBox(crate::effects::create(EffectKind::Eq, 48_000.0));
        assert_eq!(a, a);
        assert_ne!(a, b);
    }
}
