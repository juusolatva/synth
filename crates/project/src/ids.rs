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

    /// Filter mode, an index in `LowPass, HighPass, BandPass, Notch`.
    pub const FILTER_MODE: u16 = 0x0020;
    /// Base cutoff in Hz, 20..=20000 (the filter clamps further to 0.49 of the sample rate).
    pub const FILTER_CUTOFF_HZ: u16 = 0x0021;
    /// Resonance 0..=0.98.
    pub const FILTER_RESONANCE: u16 = 0x0022;
    /// Key tracking 0..=1: 1 moves the cutoff one octave per octave of pitch (around note 60).
    pub const FILTER_KEYTRACK: u16 = 0x0023;
    /// Soft-clip drive on the filter input, 0..=1 (0 = off).
    pub const FILTER_DRIVE: u16 = 0x0024;

    pub const FILTER_ATTACK_S: u16 = 0x0030;
    pub const FILTER_DECAY_S: u16 = 0x0031;
    pub const FILTER_SUSTAIN: u16 = 0x0032;
    pub const FILTER_RELEASE_S: u16 = 0x0033;

    /// LFO shape, an index in `Sine, Triangle, Saw, Square, SampleAndHold`.
    pub const LFO_WAVE: u16 = 0x0040;
    /// LFO rate in Hz, 0.01..=50.
    pub const LFO_RATE_HZ: u16 = 0x0041;
    /// 0 = free-running, 1 = restart the phase on every note-on.
    pub const LFO_RETRIGGER: u16 = 0x0042;
    /// LFO fade-in time in seconds, 0..=10 (0 = none).
    pub const LFO_FADE_S: u16 = 0x0043;

    /// Filter envelope to cutoff, in octaves at full envelope, -5..=5.
    pub const FILTER_ENV_OCT: u16 = 0x0048;
    /// LFO to pitch, in semitones at full LFO, -12..=12.
    pub const LFO_TO_PITCH_SEMIS: u16 = 0x0049;
    /// LFO to cutoff, in octaves at full LFO, -5..=5.
    pub const LFO_TO_CUTOFF_OCT: u16 = 0x004A;
    /// LFO to amplitude (tremolo) depth, 0..=1.
    pub const LFO_TO_AMP: u16 = 0x004B;
    /// LFO to pulse width, added to the width at full LFO, -0.4..=0.4.
    pub const LFO_TO_PW: u16 = 0x004C;
    /// Velocity (0..1) to cutoff, in octaves at full velocity, -5..=5.
    pub const VEL_TO_CUTOFF_OCT: u16 = 0x004D;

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
        for id in [
            synth::FILTER_MODE,
            synth::FILTER_CUTOFF_HZ,
            synth::FILTER_RESONANCE,
            synth::FILTER_KEYTRACK,
            synth::FILTER_DRIVE,
            synth::FILTER_ATTACK_S,
            synth::FILTER_DECAY_S,
            synth::FILTER_SUSTAIN,
            synth::FILTER_RELEASE_S,
            synth::LFO_WAVE,
            synth::LFO_RATE_HZ,
            synth::LFO_RETRIGGER,
            synth::LFO_FADE_S,
            synth::FILTER_ENV_OCT,
            synth::LFO_TO_PITCH_SEMIS,
            synth::LFO_TO_CUTOFF_OCT,
            synth::LFO_TO_AMP,
            synth::LFO_TO_PW,
            synth::VEL_TO_CUTOFF_OCT,
        ] {
            assert_eq!(synth::split_osc(id), None, "{id:#06x}");
        }
        assert_eq!(synth::split_osc(0x0130), None, "past the last oscillator");
        let id = ParamId::synth(5, synth::osc(2, synth::OSC_CENTS));
        assert_eq!(id.kind(), Some(ParamKind::Synth));
        assert_eq!((id.slot(), id.insert()), (5, NO_INSERT));
    }

    /// Saved projects and automation refer to these numbers.
    #[test]
    fn synth_param_ids_are_pinned_and_unique() {
        let table: [(u16, u16); 29] = [
            (synth::VOICES, 0x0000),
            (synth::LEGATO, 0x0001),
            (synth::GLIDE_S, 0x0002),
            (synth::VEL_SENS, 0x0003),
            (synth::PAN, 0x0004),
            (synth::TRIM_DB, 0x0005),
            (synth::NOISE_LEVEL, 0x0006),
            (synth::AMP_ATTACK_S, 0x0010),
            (synth::AMP_DECAY_S, 0x0011),
            (synth::AMP_SUSTAIN, 0x0012),
            (synth::AMP_RELEASE_S, 0x0013),
            (synth::FILTER_MODE, 0x0020),
            (synth::FILTER_CUTOFF_HZ, 0x0021),
            (synth::FILTER_RESONANCE, 0x0022),
            (synth::FILTER_KEYTRACK, 0x0023),
            (synth::FILTER_DRIVE, 0x0024),
            (synth::FILTER_ATTACK_S, 0x0030),
            (synth::FILTER_DECAY_S, 0x0031),
            (synth::FILTER_SUSTAIN, 0x0032),
            (synth::FILTER_RELEASE_S, 0x0033),
            (synth::LFO_WAVE, 0x0040),
            (synth::LFO_RATE_HZ, 0x0041),
            (synth::LFO_RETRIGGER, 0x0042),
            (synth::LFO_FADE_S, 0x0043),
            (synth::FILTER_ENV_OCT, 0x0048),
            (synth::LFO_TO_PITCH_SEMIS, 0x0049),
            (synth::LFO_TO_CUTOFF_OCT, 0x004A),
            (synth::LFO_TO_AMP, 0x004B),
            (synth::LFO_TO_PW, 0x004C),
        ];
        for (got, want) in table {
            assert_eq!(got, want, "{want:#06x}");
        }
        assert_eq!(synth::VEL_TO_CUTOFF_OCT, 0x004D);
        let mut ids: Vec<u16> = table.iter().map(|t| t.0).collect();
        ids.push(synth::VEL_TO_CUTOFF_OCT);
        for k in 0..synth::OSCS {
            for f in [
                synth::OSC_WAVE,
                synth::OSC_LEVEL,
                synth::OSC_SEMIS,
                synth::OSC_CENTS,
                synth::OSC_PULSE_WIDTH,
            ] {
                ids.push(synth::osc(k, f));
            }
        }
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n, "duplicate synth param id");
    }

    #[test]
    fn unknown_kind_bits() {
        assert_eq!(ParamId(0xF000_0000).kind(), None);
    }
}

/// Identifies a patch within a project. Project-local: it is 0 in preset
/// files and reassigned on import.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
pub struct PatchId(pub u32);

/// Identifies a track within a project (saved; used by sidechain references).
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
pub struct TrackId(pub u32);

/// Identifies a pattern within a project (saved; clips name their pattern).
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
pub struct PatternId(pub u32);

/// Identifies a return (send bus) within a project (saved; sends name it).
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
pub struct ReturnId(pub u32);

/// Identifies a note within a session. Not saved: reassigned on load.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NoteId(pub u64);

/// Identifies a clip within a session. Not saved: reassigned on load.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClipId(pub u64);

/// The most tracks a project can have (the engine preallocates this many strips).
pub const MAX_TRACKS: usize = 64;

/// A track's stable mixer and engine slot, `0..MAX_TRACKS`. Not saved:
/// assigned on load in track order. Display order is the `Vec` order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Slot(pub u8);
