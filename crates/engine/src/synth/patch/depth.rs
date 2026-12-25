//! What [`SynthPatch`] does with unison, the noise colour, LFO 2, the mod
//! envelope and the mod slots: their ranges and their parameters.

use dsp::lfo::{LfoWave, MAX_LFO_HZ, MIN_LFO_HZ};
use project::ids::synth as p;
use project::patch::{DEFAULT_UNISON_SPREAD, LfoSync, ModDest, ModSource, NoiseKind};
use project::patch_param::PatchParamId;

use super::{MAX_LFO_FADE_S, Raw, SynthPatch, clamp_or};

/// Most unison copies of one oscillator.
pub const MAX_UNISON: u8 = 8;
/// Widest unison detune, in cents either side of the note.
const MAX_UNI_DETUNE_CENTS: f32 = 100.0;
/// The unison detune unless set.
pub(super) const DEFAULT_UNI_DETUNE_CENTS: f32 = 15.0;

/// `current`, or the variant of `all` that `raw` names.
fn variant<T: Copy>(all: &[T], raw: Raw, current: T) -> T {
    raw.index()
        .and_then(|i| all.get(i).copied())
        .unwrap_or(current)
}

impl SynthPatch {
    /// Every slot keeps all its fields, used or not: a slot is wired up one
    /// field at a time.
    pub(super) fn sanitize_depth(&mut self) {
        let d = Self::default();
        for o in &mut self.oscs {
            o.unison_voices = o.unison_voices.clamp(1, MAX_UNISON);
            o.uni_detune_cents = clamp_or(
                o.uni_detune_cents,
                0.0,
                MAX_UNI_DETUNE_CENTS,
                DEFAULT_UNI_DETUNE_CENTS,
            );
        }
        self.unison_spread = clamp_or(self.unison_spread, 0.0, 1.0, DEFAULT_UNISON_SPREAD);
        let l = &mut self.lfo2;
        l.rate_hz = clamp_or(l.rate_hz, MIN_LFO_HZ, MAX_LFO_HZ, d.lfo2.rate_hz);
        l.fade_s = clamp_or(l.fade_s, 0.0, MAX_LFO_FADE_S, d.lfo2.fade_s);
        self.mod_env = self.mod_env.sanitized();
        for slot in &mut self.mods.0 {
            slot.amount = clamp_or(slot.amount, -1.0, 1.0, 0.0);
        }
    }

    /// Applies one of these parameters, the per-oscillator ones aside. False
    /// for any other index.
    pub(super) fn set_depth(&mut self, param: u16, raw: Raw) -> bool {
        let v = raw.0;
        match param {
            p::NOISE_KIND => {
                let all = [NoiseKind::White, NoiseKind::Pink];
                self.noise_kind = variant(&all, raw, self.noise_kind);
            }
            p::UNISON_SPREAD => self.unison_spread = v,
            p::MOD_ATTACK_S => self.mod_env.attack_s = v,
            p::MOD_DECAY_S => self.mod_env.decay_s = v,
            p::MOD_SUSTAIN => self.mod_env.sustain = v,
            p::MOD_RELEASE_S => self.mod_env.release_s = v,
            p::LFO_SYNC => self.lfo.sync = variant(&LfoSync::ALL, raw, self.lfo.sync),
            p::LFO2_SYNC => self.lfo2.sync = variant(&LfoSync::ALL, raw, self.lfo2.sync),
            p::LFO2_WAVE => {
                if let Some(w) = raw.index().and_then(LfoWave::from_index) {
                    self.lfo2.wave = w;
                }
            }
            p::LFO2_RATE_HZ => self.lfo2.rate_hz = v,
            p::LFO2_RETRIGGER => {
                if let Some(b) = raw.whole() {
                    self.lfo2.retrigger = b != 0.0;
                }
            }
            p::LFO2_FADE_S => self.lfo2.fade_s = v,
            _ => return self.set_slot(param, raw),
        }
        true
    }

    fn set_slot(&mut self, param: u16, raw: Raw) -> bool {
        let Some((i, field)) = PatchParamId(param).mod_slot() else {
            return false;
        };
        let slot = &mut self.mods.0[usize::from(i)];
        match field {
            p::ModField::From => slot.from = variant(&ModSource::ALL, raw, slot.from),
            p::ModField::To => slot.to = variant(&ModDest::ALL, raw, slot.to),
            p::ModField::Via => slot.via = variant(&ModSource::ALL, raw, slot.via),
            _ => slot.amount = raw.0,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsp::adsr::AdsrParams;
    use project::patch::ModSlot;

    fn set(patch: &mut SynthPatch, pairs: &[(u16, f32)]) {
        for &(param, v) in pairs {
            assert!(patch.set(param, v), "{param:#06x}");
        }
    }

    #[test]
    fn set_reaches_every_field() {
        let mut s = SynthPatch::default();
        set(
            &mut s,
            &[
                (p::NOISE_KIND, 1.0),
                (p::osc(2, p::OSC_UNISON), 6.6),
                (p::osc(2, p::OSC_UNI_DETUNE), 30.0),
                (p::UNISON_SPREAD, 0.9),
                (p::MOD_ATTACK_S, 0.1),
                (p::MOD_DECAY_S, 0.2),
                (p::MOD_SUSTAIN, 0.3),
                (p::MOD_RELEASE_S, 0.4),
                (p::LFO_SYNC, 5.0),
                (p::LFO2_WAVE, 4.0),
                (p::LFO2_RATE_HZ, 7.0),
                (p::LFO2_RETRIGGER, 1.0),
                (p::LFO2_FADE_S, 2.0),
                (p::LFO2_SYNC, 15.0),
                (p::mod_slot(7, p::ModField::From), 2.0),
                (p::mod_slot(7, p::ModField::To), 13.0),
                (p::mod_slot(7, p::ModField::Amount), -0.5),
                (p::mod_slot(7, p::ModField::Via), 6.0),
            ],
        );
        assert_eq!(s.noise_kind, NoiseKind::Pink);
        assert_eq!(
            (s.oscs[2].unison_voices, s.oscs[2].uni_detune_cents),
            (7, 30.0)
        );
        assert_eq!(s.unison_spread, 0.9);
        assert_eq!(
            s.mod_env,
            AdsrParams {
                attack_s: 0.1,
                decay_s: 0.2,
                sustain: 0.3,
                release_s: 0.4
            }
        );
        assert_eq!(s.lfo.sync, LfoSync::N1_4D);
        assert_eq!(
            (s.lfo2.wave, s.lfo2.rate_hz, s.lfo2.retrigger, s.lfo2.fade_s),
            (LfoWave::SampleAndHold, 7.0, true, 2.0)
        );
        assert_eq!(s.lfo2.sync, LfoSync::N1_32T);
        let slot = ModSlot {
            from: ModSource::Lfo2,
            to: ModDest::Pan,
            amount: -0.5,
            via: ModSource::Velocity,
        };
        assert_eq!(s.mods.0[7], slot);
        // A value that names no variant changes nothing.
        let before = s;
        set(
            &mut s,
            &[
                (p::NOISE_KIND, 2.0),
                (p::LFO_SYNC, -1.0),
                (p::mod_slot(7, p::ModField::From), 8.0),
                (p::mod_slot(7, p::ModField::To), f32::NAN),
            ],
        );
        assert_eq!(s, before);
        assert!(!s.set(p::mod_slot(7, p::ModField::Via) + 1, 1.0));
    }

    #[test]
    fn sanitize_clamps_and_keeps_unused_slots() {
        let mut s = SynthPatch::default();
        s.oscs[0].unison_voices = 0;
        s.oscs[1].unison_voices = 99;
        s.oscs[0].uni_detune_cents = f32::NAN;
        s.unison_spread = 2.0;
        s.lfo2.rate_hz = f32::NAN;
        s.lfo2.fade_s = -1.0;
        s.mod_env.sustain = 4.0;
        // Only an amount, and only a destination.
        s.mods.0[0].amount = 9.0;
        s.mods.0[1].amount = f32::NAN;
        s.mods.0[2].to = ModDest::Cutoff;
        let c = s.sanitized();
        assert_eq!((c.oscs[0].unison_voices, c.oscs[1].unison_voices), (1, 8));
        assert_eq!(c.oscs[0].uni_detune_cents, DEFAULT_UNI_DETUNE_CENTS);
        assert_eq!((c.unison_spread, c.mod_env.sustain), (1.0, 1.0));
        assert_eq!((c.lfo2.rate_hz, c.lfo2.fade_s), (5.0, 0.0));
        assert_eq!((c.mods.0[0].amount, c.mods.0[1].amount), (1.0, 0.0));
        assert_eq!(c.mods.0[2].to, ModDest::Cutoff);
    }
}
