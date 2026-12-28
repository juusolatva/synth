//! The plucked string of a patch (PLAN.md 3.7): its settings, ranges and
//! parameters.

use dsp::string::StringSettings;
use project::ids::synth as p;

use super::{Raw, SynthPatch, clamp_or};

/// What [`SoundModel::String`](project::patch::SoundModel::String) plays.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StringPatch {
    /// What each voice's string is set to.
    pub voice: StringSettings,
    /// Level of the open strings ringing along, 0..=1 (0 = off). Drum pads
    /// have no ringing strings and ignore it.
    pub ring: f32,
}

impl SynthPatch {
    pub(super) fn sanitize_string(&mut self) {
        let d = StringSettings::default();
        let s = &mut self.string.voice;
        s.decay_s = clamp_or(s.decay_s, 0.3, 20.0, d.decay_s);
        s.brightness = clamp_or(s.brightness, 0.0, 1.0, d.brightness);
        s.pick_pos = clamp_or(s.pick_pos, 0.02, 0.5, d.pick_pos);
        s.pickup_pos = clamp_or(s.pickup_pos, 0.02, 0.45, d.pickup_pos);
        s.hardness = clamp_or(s.hardness, 0.0, 1.0, d.hardness);
        s.mute = clamp_or(s.mute, 0.0, 1.0, d.mute);
        s.beat_cents = clamp_or(s.beat_cents, 0.0, 10.0, d.beat_cents);
        s.unevenness = clamp_or(s.unevenness, 0.0, 1.0, d.unevenness);
        s.feedback = clamp_or(s.feedback, 0.0, 1.0, d.feedback);
        self.string.ring = clamp_or(self.string.ring, 0.0, 1.0, 0.0);
    }

    /// Applies one string parameter. False for any other index.
    pub(super) fn set_string(&mut self, param: u16, raw: Raw) -> bool {
        let s = &mut self.string.voice;
        let field = match param {
            p::STRING_DECAY_S => &mut s.decay_s,
            p::STRING_BRIGHTNESS => &mut s.brightness,
            p::STRING_PICK_POS => &mut s.pick_pos,
            p::STRING_PICKUP_POS => &mut s.pickup_pos,
            p::STRING_HARDNESS => &mut s.hardness,
            p::STRING_MUTE => &mut s.mute,
            p::STRING_BEAT_CENTS => &mut s.beat_cents,
            p::STRING_UNEVENNESS => &mut s.unevenness,
            p::STRING_RING => &mut self.string.ring,
            p::STRING_FEEDBACK => &mut s.feedback,
            _ => return false,
        };
        *field = raw.0;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use project::patch::{PatchSpec, StringSpec};

    #[test]
    fn a_spec_compiles_to_its_string() {
        let spec = PatchSpec {
            string: StringSpec {
                decay_s: 1.0,
                brightness: 0.1,
                pick_pos: 0.2,
                pickup_pos: 0.3,
                hardness: 0.4,
                mute: 0.5,
                beat_cents: 6.0,
                unevenness: 0.7,
                ring: 0.8,
                feedback: 0.9,
            },
            ..PatchSpec::default()
        };
        let mut set = SynthPatch::default();
        let values = [1.0, 0.1, 0.2, 0.3, 0.4, 0.5, 6.0, 0.7, 0.8, 0.9];
        for (id, value) in (p::STRING_DECAY_S..).zip(values) {
            assert!(set.set(id, value), "{id:#06x}");
        }
        assert_eq!(crate::synth::compile_patch(&spec).string, set.string);
    }

    /// The engine keeps its own copy of the defaults.
    #[test]
    fn the_defaults_are_those_of_a_patch() {
        let plain = crate::synth::compile_patch(&PatchSpec::default());
        assert_eq!(plain.string, StringPatch::default());
    }

    #[test]
    fn hostile_values_are_limited() {
        let mut patch = SynthPatch::default();
        for id in p::STRING_DECAY_S..=p::STRING_FEEDBACK {
            patch.set(id, f32::NAN);
        }
        assert_eq!(patch.sanitized().string, StringPatch::default());
        for id in p::STRING_DECAY_S..=p::STRING_FEEDBACK {
            patch.set(id, f32::INFINITY);
        }
        let s = patch.sanitized().string;
        assert_eq!((s.voice.decay_s, s.ring), (20.0, 1.0));
    }
}
