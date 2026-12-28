//! The rows of the plucked string (PLAN.md 3.7): the one place that states
//! its ranges and defaults.

use super::{ParamUnit, PatchParamDesc, PatchParamId, Range, Section, Steps};
use crate::ids::synth as p;
use crate::patch::PatchSpec;

const fn row(id: u16, name: &'static str, unit: ParamUnit) -> PatchParamDesc {
    PatchParamDesc::new(PatchParamId(id), Section::String, name, unit)
}

/// A plain 0..1 knob.
const fn knob(id: u16, name: &'static str, default: f32) -> PatchParamDesc {
    row(id, name, ParamUnit::None).range(Range {
        min: 0.0,
        max: 1.0,
        default,
    })
}

/// A place on the string, shown in percent of its length.
const fn position(id: u16, name: &'static str, range: Range) -> PatchParamDesc {
    row(id, name, ParamUnit::Percent).range(range).steps(Steps {
        coarse: 0.01,
        fine: 0.001,
    })
}

/// In id order, which `StringSpec::default` relies on.
pub(crate) const STRING_ROWS: [PatchParamDesc; 10] = [
    row(p::STRING_DECAY_S, "Decay", ParamUnit::Ms)
        .log()
        .range(Range {
            min: 0.3,
            max: 20.0,
            default: 7.0,
        }),
    knob(p::STRING_BRIGHTNESS, "Brightness", 0.7),
    position(
        p::STRING_PICK_POS,
        "Pick position",
        Range {
            min: 0.02,
            max: 0.5,
            default: 0.14,
        },
    ),
    position(
        p::STRING_PICKUP_POS,
        "Pickup position",
        Range {
            min: 0.02,
            max: 0.45,
            default: 0.13,
        },
    ),
    knob(p::STRING_HARDNESS, "Pick hardness", 0.6),
    knob(p::STRING_MUTE, "Palm mute", 0.0),
    // Whole cents: the value is shown without decimals.
    row(p::STRING_BEAT_CENTS, "Beating", ParamUnit::Cents)
        .range(Range {
            min: 0.0,
            max: 10.0,
            default: 3.0,
        })
        .steps(Steps {
            coarse: 1.0,
            fine: 1.0,
        }),
    knob(p::STRING_UNEVENNESS, "Uneven picking", 0.0),
    knob(p::STRING_RING, "Ringing strings", 0.0),
    knob(p::STRING_FEEDBACK, "Feedback", 0.0),
];

/// The string field `id` names, shared and mutable, as `f32_slot!` of the
/// parent.
macro_rules! string_slot {
    ($name:ident $(, $m:tt)?) => {
        pub(super) fn $name(&$($m)? self, id: PatchParamId) -> Option<&$($m)? f32> {
            let s = &$($m)? self.string;
            Some(match id.0 {
                p::STRING_DECAY_S => &$($m)? s.decay_s,
                p::STRING_BRIGHTNESS => &$($m)? s.brightness,
                p::STRING_PICK_POS => &$($m)? s.pick_pos,
                p::STRING_PICKUP_POS => &$($m)? s.pickup_pos,
                p::STRING_HARDNESS => &$($m)? s.hardness,
                p::STRING_MUTE => &$($m)? s.mute,
                p::STRING_BEAT_CENTS => &$($m)? s.beat_cents,
                p::STRING_UNEVENNESS => &$($m)? s.unevenness,
                p::STRING_RING => &$($m)? s.ring,
                p::STRING_FEEDBACK => &$($m)? s.feedback,
                _ => return None,
            })
        }
    };
}

impl PatchSpec {
    string_slot!(string_ref);
    string_slot!(string_mut, mut);
}

impl PatchParamId {
    /// Whether the parameter is one of the string's, which a build before file
    /// version 9 does not know.
    #[must_use]
    pub fn is_string(self) -> bool {
        matches!(self.0, p::STRING_DECAY_S..=p::STRING_FEEDBACK)
    }

    /// Whether the parameter only moves the oscillators, which a string
    /// replaces.
    pub(super) fn needs_oscillators(self) -> bool {
        p::split_osc(self.0).is_some()
            || matches!(
                self.0,
                p::UNISON_SPREAD | p::NOISE_FM_DEPTH | p::NOISE_FM_RATE_HZ | p::LFO_TO_PW
            )
    }
}
