//! Parameter addressing shared by the synth, mixer and automation (PLAN.md 2.5).

/// What a [`ParamId`] points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ParamKind {
    Synth = 0,
    TrackStrip = 1,
    ReturnStrip = 2,
    Master = 3,
}

impl ParamKind {
    const fn from_bits(bits: u32) -> Option<Self> {
        Some(match bits {
            0 => Self::Synth,
            1 => Self::TrackStrip,
            2 => Self::ReturnStrip,
            3 => Self::Master,
            _ => return None,
        })
    }
}

/// `insert` value meaning "a parameter of the strip or synth itself".
pub const NO_INSERT: u8 = 0xF;

/// A parameter address packed into 32 bits: `kind:4 | slot:8 | insert:4 | param:16`.
/// No strings or hashing reach the audio thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParamId(pub u32);

impl ParamId {
    /// `insert` must be `0..=7` or [`NO_INSERT`].
    #[must_use]
    pub const fn new(kind: ParamKind, slot: u8, insert: u8, param: u16) -> Self {
        assert!(
            insert <= 7 || insert == NO_INSERT,
            "insert slot out of range"
        );
        Self(((kind as u32) << 28) | ((slot as u32) << 20) | ((insert as u32) << 16) | param as u32)
    }

    /// A parameter of the synth instrument on track `slot`.
    #[must_use]
    pub const fn synth(slot: u8, param: u16) -> Self {
        Self::new(ParamKind::Synth, slot, NO_INSERT, param)
    }

    /// A parameter of the master strip itself.
    #[must_use]
    pub const fn master(param: u16) -> Self {
        Self::new(ParamKind::Master, 0, NO_INSERT, param)
    }

    #[must_use]
    pub const fn kind(self) -> Option<ParamKind> {
        ParamKind::from_bits(self.0 >> 28)
    }

    #[must_use]
    pub const fn slot(self) -> u8 {
        (self.0 >> 20) as u8
    }

    #[must_use]
    pub const fn insert(self) -> u8 {
        ((self.0 >> 16) & 0xF) as u8
    }

    #[must_use]
    pub const fn param(self) -> u16 {
        self.0 as u16
    }
}

/// Parameter indexes of a strip itself (`insert == NO_INSERT`).
pub mod strip {
    /// Fader level in dB.
    pub const FADER_DB: u16 = 0;
}

/// Parameter indexes of a synth patch (`kind == Synth`, `insert == NO_INSERT`).
///
/// Values are plain `f32`s in the patch field's own unit (see PLAN.md 3.7).
/// Discrete settings use whole numbers: a waveform is its index in
/// `Sine, Triangle, Saw, Square`, and booleans are 0 or 1. Indexes are stable
/// (automation and saved mappings use them), so new ones are only appended.
pub mod synth {
    /// Voice count, 1..=16. 1 is mono (with the note stack and glide).
    pub const VOICES: u16 = 0x0000;
    /// Mono only: overlapping notes change pitch without retriggering.
    pub const LEGATO: u16 = 0x0001;
    /// Mono only: pitch glide time constant in seconds (0 = off).
    pub const GLIDE_S: u16 = 0x0002;
    /// Velocity sensitivity 0..1: `amp = lerp(1, velocity, vel_sens)`.
    pub const VEL_SENS: u16 = 0x0003;
    /// -1 (left) to 1 (right).
    pub const PAN: u16 = 0x0004;
    pub const TRIM_DB: u16 = 0x0005;
    /// White noise level 0..1.
    pub const NOISE_LEVEL: u16 = 0x0006;

    pub const AMP_ATTACK_S: u16 = 0x0010;
    pub const AMP_DECAY_S: u16 = 0x0011;
    pub const AMP_SUSTAIN: u16 = 0x0012;
    pub const AMP_RELEASE_S: u16 = 0x0013;
    // 0x0020.. filter, 0x0030.. filter envelope, 0x0040.. LFO and routings (M3).

    /// Number of oscillators per voice.
    pub const OSCS: u8 = 3;
    const OSC_BASE: u16 = 0x0100;
    const OSC_STRIDE: u16 = 0x0010;
    /// Per-oscillator fields, combined with [`osc`].
    pub const OSC_WAVE: u16 = 0;
    pub const OSC_LEVEL: u16 = 1;
    pub const OSC_SEMIS: u16 = 2;
    pub const OSC_CENTS: u16 = 3;
    pub const OSC_PULSE_WIDTH: u16 = 4;

    /// The parameter index of `field` (an `OSC_*` constant) on oscillator `index`.
    #[must_use]
    pub const fn osc(index: u8, field: u16) -> u16 {
        assert!(
            index < OSCS && field < OSC_STRIDE,
            "oscillator parameter out of range"
        );
        OSC_BASE + index as u16 * OSC_STRIDE + field
    }

    /// The inverse of [`osc`]: `(index, field)` if `param` is an oscillator parameter.
    #[must_use]
    pub const fn split_osc(param: u16) -> Option<(u8, u16)> {
        if param < OSC_BASE || param >= OSC_BASE + OSCS as u16 * OSC_STRIDE {
            return None;
        }
        let rel = param - OSC_BASE;
        Some(((rel / OSC_STRIDE) as u8, rel % OSC_STRIDE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let id = ParamId::new(ParamKind::ReturnStrip, 7, 3, 0xBEEF);
        assert_eq!(id.kind(), Some(ParamKind::ReturnStrip));
        assert_eq!(id.slot(), 7);
        assert_eq!(id.insert(), 3);
        assert_eq!(id.param(), 0xBEEF);

        let m = ParamId::master(strip::FADER_DB);
        assert_eq!(m.kind(), Some(ParamKind::Master));
        assert_eq!((m.slot(), m.insert(), m.param()), (0, NO_INSERT, 0));

        let max = ParamId::new(ParamKind::Master, 255, NO_INSERT, u16::MAX);
        assert_eq!(
            (max.slot(), max.insert(), max.param()),
            (255, NO_INSERT, u16::MAX)
        );
    }

    #[test]
    fn synth_osc_params_round_trip() {
        for i in 0..synth::OSCS {
            for f in [synth::OSC_WAVE, synth::OSC_LEVEL, synth::OSC_PULSE_WIDTH] {
                assert_eq!(synth::split_osc(synth::osc(i, f)), Some((i, f)));
            }
        }
        assert_eq!(synth::osc(1, synth::OSC_LEVEL), 0x0111);
        assert_eq!(synth::split_osc(synth::AMP_RELEASE_S), None);
        assert_eq!(synth::split_osc(0x0130), None, "past the last oscillator");
        let id = ParamId::synth(5, synth::osc(2, synth::OSC_CENTS));
        assert_eq!(id.kind(), Some(ParamKind::Synth));
        assert_eq!((id.slot(), id.insert()), (5, NO_INSERT));
    }

    #[test]
    fn unknown_kind_bits() {
        assert_eq!(ParamId(0xF000_0000).kind(), None);
    }
}
