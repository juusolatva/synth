//! Parameter addressing shared by the synth, mixer and automation (PLAN.md 2.5).

/// What a [`ParamId`] points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ParamKind {
    Synth = 0,
    TrackStrip = 1,
    ReturnStrip = 2,
    Master = 3,
    /// The channel strip of one drum pad or synth on a track: `slot` is the
    /// track's, and `param` carries the sub ([`ParamId::for_sub`]).
    SubStrip = 4,
}

impl ParamKind {
    const fn from_bits(bits: u32) -> Option<Self> {
        Some(match bits {
            0 => Self::Synth,
            1 => Self::TrackStrip,
            2 => Self::ReturnStrip,
            3 => Self::Master,
            4 => Self::SubStrip,
            _ => return None,
        })
    }
}

/// `insert` value meaning "a parameter of the strip or synth itself".
pub const NO_INSERT: u8 = 0xF;

/// Where a [`ParamKind::SubStrip`] address keeps its sub inside `param`, above
/// every strip and effect index and below [`insert::BYPASS`].
const SUB_SHIFT: u32 = 10;
const SUB_MASK: u32 = 0x1F << SUB_SHIFT;

/// A parameter address packed into 32 bits: `kind:4 | slot:8 | insert:4 | param:16`.
/// No strings or hashing reach the audio thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParamId(pub u32);

impl ParamId {
    /// `insert` must be `0..=7` or [`NO_INSERT`].
    #[must_use]
    pub fn new(
        kind: ParamKind,
        slot: impl Into<Slot>,
        insert: impl Into<InsertIdx>,
        param: impl Into<ParamIndex>,
    ) -> Self {
        let (slot, insert, param) = (slot.into().0, insert.into().0, param.into().0);
        assert!(
            insert <= 7 || insert == NO_INSERT,
            "insert slot out of range"
        );
        Self(((kind as u32) << 28) | ((slot as u32) << 20) | ((insert as u32) << 16) | param as u32)
    }

    /// A parameter of the synth instrument on track `slot`.
    #[must_use]
    pub fn synth(slot: impl Into<Slot>, param: impl Into<ParamIndex>) -> Self {
        Self::new(ParamKind::Synth, slot, InsertIdx(NO_INSERT), param)
    }

    /// A parameter of the master strip itself.
    #[must_use]
    pub fn master(param: impl Into<ParamIndex>) -> Self {
        Self::new(ParamKind::Master, Slot(0), InsertIdx(NO_INSERT), param)
    }

    /// A parameter of the strip of track `slot` itself.
    #[must_use]
    pub fn track_strip(slot: impl Into<Slot>, param: impl Into<ParamIndex>) -> Self {
        Self::new(ParamKind::TrackStrip, slot, InsertIdx(NO_INSERT), param)
    }

    /// A parameter of the return strip in `slot` itself.
    #[must_use]
    pub fn return_strip(slot: impl Into<Slot>, param: impl Into<ParamIndex>) -> Self {
        Self::new(ParamKind::ReturnStrip, slot, InsertIdx(NO_INSERT), param)
    }

    /// A parameter of insert `insert` (`0..MAX_INSERTS`) on track `slot`.
    #[must_use]
    pub fn track_insert(
        slot: impl Into<Slot>,
        insert: impl Into<InsertIdx>,
        param: impl Into<ParamIndex>,
    ) -> Self {
        Self::new(ParamKind::TrackStrip, slot, insert, param)
    }

    /// A parameter of insert `insert` (`0..MAX_INSERTS`) on the return in `slot`.
    #[must_use]
    pub fn return_insert(
        slot: impl Into<Slot>,
        insert: impl Into<InsertIdx>,
        param: impl Into<ParamIndex>,
    ) -> Self {
        Self::new(ParamKind::ReturnStrip, slot, insert, param)
    }

    /// A parameter of insert `insert` (`0..MAX_INSERTS`) on the master strip.
    #[must_use]
    pub fn master_insert(insert: impl Into<InsertIdx>, param: impl Into<ParamIndex>) -> Self {
        Self::new(ParamKind::Master, Slot(0), insert, param)
    }

    /// The same parameter on the channel strip `sub` of the track: `self` is
    /// a `TrackStrip` address of the strip or one of its inserts, with an
    /// index below 1024 or [`insert::BYPASS`].
    #[must_use]
    pub fn for_sub(self, sub: u8) -> Self {
        assert!(sub <= SYNTH_SUB, "sub out of range");
        assert!(
            u32::from(self.param()) & SUB_MASK == 0,
            "parameter index too large for a sub"
        );
        let address = self.0 & 0x0FFF_FFFF;
        let kind = (ParamKind::SubStrip as u32) << 28;
        Self(kind | address | (u32::from(sub) << SUB_SHIFT))
    }

    /// The sub of a `SubStrip` address.
    #[must_use]
    pub const fn sub(self) -> u8 {
        ((self.0 & SUB_MASK) >> SUB_SHIFT) as u8
    }

    /// This address with the sub bits cleared, so `param` is the plain strip
    /// or effect index again.
    #[must_use]
    pub const fn without_sub(self) -> Self {
        Self(self.0 & !SUB_MASK)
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

/// The most returns (send buses) a project can have.
pub const MAX_RETURNS: usize = 8;

/// The most insert effects on one strip (fits the 4-bit `insert` field below [`NO_INSERT`]).
pub const MAX_INSERTS: usize = 8;

/// The most insert effects on one instrument channel.
pub const MAX_CHANNEL_INSERTS: usize = 4;

/// The sub of a synth's channel on its track; a drum pad's sub is its position
/// in the kit, below this.
pub const SYNTH_SUB: u8 = 16;

/// Parameter indexes of a strip itself (`insert == NO_INSERT`).
pub mod strip {
    /// Fader level in dB; valid on tracks, returns and master.
    pub const FADER_DB: u16 = 0;
    /// Trim in dB; tracks and returns.
    pub const TRIM_DB: u16 = 1;
    /// Pan -1..=1; tracks and returns.
    pub const PAN: u16 = 2;
    /// Send level in dB to return slot `0..8` (add the slot); at or below -90 means off. Tracks only.
    pub const SEND_LEVEL_DB_BASE: u16 = 0x10;
    /// Send position to return slot `0..8` (add the slot): 0.0 = post-fader, else pre-fader. Tracks only.
    pub const SEND_PRE_BASE: u16 = 0x20;
    /// Master only: limiter ceiling in dB, -24..=0.
    pub const LIMITER_CEILING_DB: u16 = 0x30;
    /// Master only: limiter release in ms, 1..=2000.
    pub const LIMITER_RELEASE_MS: u16 = 0x31;
}

/// Parameter indexes of an insert (`insert` is its position). Effect parameters
/// use the effect's own index (`0..0x100`); this holds the ones every insert has.
pub mod insert {
    /// 0.0 = active, anything else = bypassed (a ramped crossfade).
    pub const BYPASS: u16 = 0x8000;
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
    /// Mono only: pitch glide time constant (0 = off). Stored in the project
    /// in milliseconds (`glide_ms`, [`ParamUnit::StoredMs`](crate::patch_param::ParamUnit::StoredMs));
    /// only `engine_value` converts to the engine's seconds.
    pub const GLIDE_S: u16 = 0x0002;
    /// Velocity sensitivity 0..1: `amp = lerp(1, velocity, vel_sens)`.
    pub const VEL_SENS: u16 = 0x0003;
    /// -1 (left) to 1 (right).
    pub const PAN: u16 = 0x0004;
    pub const TRIM_DB: u16 = 0x0005;
    /// Noise level 0..1.
    pub const NOISE_LEVEL: u16 = 0x0006;
    /// One-shot decay of the noise level in seconds, 0..=30 (0 = off).
    pub const NOISE_ENV_DECAY_S: u16 = 0x0007;
    /// Time the noise level stays full before its decay, in seconds, 0..=4
    /// (0 = none).
    pub const NOISE_ENV_HOLD_S: u16 = 0x0008;
    /// Attack time of the noise level envelope in seconds, 0..=1 (0 = the
    /// shortest).
    pub const NOISE_ENV_ATTACK_S: u16 = 0x0009;
    /// Noise modulating the oscillator pitches: relative RMS deviation 0..=0.5
    /// (0 = off).
    pub const NOISE_FM_DEPTH: u16 = 0x000A;
    /// Low-pass corner of that noise in Hz, 10..=5000.
    pub const NOISE_FM_RATE_HZ: u16 = 0x000B;
    /// Noise colour, an index in `White, Pink`.
    pub const NOISE_KIND: u16 = 0x000C;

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

    /// The mod envelope, which acts only through the mod slots.
    pub const MOD_ATTACK_S: u16 = 0x0038;
    pub const MOD_DECAY_S: u16 = 0x0039;
    pub const MOD_SUSTAIN: u16 = 0x003A;
    pub const MOD_RELEASE_S: u16 = 0x003B;

    /// LFO shape, an index in `Sine, Triangle, Saw, Square, SampleAndHold`.
    pub const LFO_WAVE: u16 = 0x0040;
    /// LFO rate in Hz, 0.01..=50.
    pub const LFO_RATE_HZ: u16 = 0x0041;
    /// 0 = free-running, 1 = restart the phase on every note-on.
    pub const LFO_RETRIGGER: u16 = 0x0042;
    /// LFO fade-in time in seconds, 0..=10 (0 = none).
    pub const LFO_FADE_S: u16 = 0x0043;
    /// Tempo sync of the LFO, an index in
    /// [`LfoSync::ALL`](crate::patch::LfoSync::ALL) (0 = off).
    pub const LFO_SYNC: u16 = 0x0044;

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

    /// Pitch envelope amount in semitones, -48..=48 (0 = off).
    pub const PITCH_ENV_SEMIS: u16 = 0x0050;
    /// Pitch envelope decay to -60 dB in seconds, 0.001..=4.
    pub const PITCH_ENV_DECAY_S: u16 = 0x0051;

    /// Stereo spread of the unison copies of every oscillator, 0..=1.
    pub const UNISON_SPREAD: u16 = 0x0060;

    /// T60 of a string's fundamental at E2 in seconds, 0.3..=20.
    pub const STRING_DECAY_S: u16 = 0x0080;
    /// How bright the string's loop keeps the sound, 0..=1.
    pub const STRING_BRIGHTNESS: u16 = 0x0081;
    /// Where the string is picked, as a fraction of its length, 0.02..=0.5.
    pub const STRING_PICK_POS: u16 = 0x0082;
    /// Where the pickup sits, as a fraction of the open string, 0.02..=0.45.
    pub const STRING_PICKUP_POS: u16 = 0x0083;
    /// Pick hardness, 0..=1.
    pub const STRING_HARDNESS: u16 = 0x0084;
    /// Palm mute, 0..=1 (0 = open).
    pub const STRING_MUTE: u16 = 0x0085;
    /// Distance of the two polarisations in cents, 0..=10.
    pub const STRING_BEAT_CENTS: u16 = 0x0086;
    /// How unevenly the plucks come, 0..=1 (0 = all alike).
    pub const STRING_UNEVENNESS: u16 = 0x0087;
    /// Level of the open strings ringing along, 0..=1 (0 = off).
    pub const STRING_RING: u16 = 0x0088;
    /// How far a held note turns towards its octave, 0..=1 (0 = off).
    pub const STRING_FEEDBACK: u16 = 0x0089;

    /// The second LFO, as the first; it acts only through the mod slots.
    pub const LFO2_WAVE: u16 = 0x0070;
    pub const LFO2_RATE_HZ: u16 = 0x0071;
    pub const LFO2_RETRIGGER: u16 = 0x0072;
    pub const LFO2_FADE_S: u16 = 0x0073;
    pub const LFO2_SYNC: u16 = 0x0074;

    /// Number of mod slots of a patch.
    pub const MOD_SLOTS: u8 = 8;
    /// The first id of the mod slots; [`mod_slot`] makes the rest.
    pub const MOD_SLOT_BASE: u16 = 0x0200;
    const MOD_SLOT_STRIDE: u16 = ModField::ALL.len() as u16;
    /// A field of a mod slot, in id order.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ModField {
        /// Indexes [`ModSource::ALL`](crate::patch::ModSource::ALL).
        From,
        /// Indexes [`ModDest::ALL`](crate::patch::ModDest::ALL).
        To,
        /// -1..=1.
        Amount,
        /// Indexes [`ModSource::ALL`](crate::patch::ModSource::ALL).
        Via,
    }

    impl ModField {
        /// Every field, by its place in a slot's ids.
        pub const ALL: [Self; 4] = [Self::From, Self::To, Self::Amount, Self::Via];
    }

    /// The parameter id of `field` of mod slot `slot`.
    #[must_use]
    pub const fn mod_slot(slot: u8, field: ModField) -> u16 {
        assert!(slot < MOD_SLOTS, "mod slot out of range");
        MOD_SLOT_BASE + slot as u16 * MOD_SLOT_STRIDE + field as u16
    }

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
    /// Fixed frequency in Hz, 10..=20000 (0 = off, follow the note).
    pub const OSC_FIXED_HZ: u16 = 5;
    /// One-shot decay of the oscillator level in seconds, 0..=30 (0 = off).
    pub const OSC_ENV_DECAY_S: u16 = 6;
    /// Unison copies, 1..=8.
    pub const OSC_UNISON: u16 = 7;
    /// How far the outermost unison copies sit from the note, 0..=100 cents.
    pub const OSC_UNI_DETUNE: u16 = 8;

    /// A drum kit pad's parameters are a synth index with the pad number
    /// above [`PAD_SHIFT`] bits.
    pub const PAD_SHIFT: u16 = 10;
    pub const INDEX_MASK: u16 = 0x3FF;

    /// The address of parameter `index` of pad `pad`.
    #[must_use]
    pub const fn pad_param(pad: u8, index: u16) -> u16 {
        assert!(
            (pad as u16) < 1 << (16 - PAD_SHIFT) && index <= INDEX_MASK,
            "pad parameter out of range"
        );
        ((pad as u16) << PAD_SHIFT) | index
    }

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

/// Identifies a drum kit within a project (saved; a track's instrument names it).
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
pub struct KitId(pub u32);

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

/// Project-level address of a strip (stable ids, not slots).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StripId {
    Track(TrackId),
    Return(ReturnId),
    Master,
    /// The instrument channel of a patch (`Project::channels`).
    Channel(PatchId),
}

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

impl From<u8> for Slot {
    fn from(slot: u8) -> Self {
        Self(slot)
    }
}

/// The position of an insert on a strip (`0..MAX_INSERTS`), or [`NO_INSERT`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InsertIdx(pub u8);

impl From<u8> for InsertIdx {
    fn from(insert: u8) -> Self {
        Self(insert)
    }
}

/// A parameter's index within its strip, insert or synth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ParamIndex(pub u16);

impl From<u16> for ParamIndex {
    fn from(param: u16) -> Self {
        Self(param)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch_param::PatchParamId;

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
        let table: [(u16, u16); 36] = [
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
            (synth::NOISE_ENV_DECAY_S, 0x0007),
            (synth::NOISE_ENV_HOLD_S, 0x0008),
            (synth::NOISE_ENV_ATTACK_S, 0x0009),
            (synth::NOISE_FM_DEPTH, 0x000A),
            (synth::NOISE_FM_RATE_HZ, 0x000B),
            (synth::PITCH_ENV_SEMIS, 0x0050),
            (synth::PITCH_ENV_DECAY_S, 0x0051),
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
                synth::OSC_FIXED_HZ,
                synth::OSC_ENV_DECAY_S,
            ] {
                ids.push(synth::osc(k, f));
            }
        }
        assert_eq!((synth::OSC_FIXED_HZ, synth::OSC_ENV_DECAY_S), (5, 6));
        // Every synth index leaves the pad bits free.
        assert!(ids.iter().all(|&id| id < 1 << synth::PAD_SHIFT), "{ids:?}");
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n, "duplicate synth param id");
    }

    #[test]
    fn unison_modulation_and_sync_ids_are_pinned() {
        let table: [(u16, u16); 15] = [
            (synth::NOISE_KIND, 0x000C),
            (synth::MOD_ATTACK_S, 0x0038),
            (synth::MOD_DECAY_S, 0x0039),
            (synth::MOD_SUSTAIN, 0x003A),
            (synth::MOD_RELEASE_S, 0x003B),
            (synth::LFO_SYNC, 0x0044),
            (synth::UNISON_SPREAD, 0x0060),
            (synth::LFO2_WAVE, 0x0070),
            (synth::LFO2_RATE_HZ, 0x0071),
            (synth::LFO2_RETRIGGER, 0x0072),
            (synth::LFO2_FADE_S, 0x0073),
            (synth::LFO2_SYNC, 0x0074),
            (synth::mod_slot(0, synth::ModField::From), 0x0200),
            (synth::mod_slot(7, synth::ModField::Via), 0x021F),
            (synth::osc(2, synth::OSC_UNI_DETUNE), 0x0128),
        ];
        for (got, want) in table {
            assert_eq!(got, want, "{want:#06x}");
            assert!(got < 1 << synth::PAD_SHIFT, "the pad bits are free");
        }
        assert_eq!((synth::OSC_UNISON, synth::OSC_UNI_DETUNE), (7, 8));
        let split = |id| PatchParamId(id).mod_slot();
        assert_eq!(split(0x0206), Some((1, synth::ModField::Amount)));
        assert_eq!(split(0x0220), None);
    }

    #[test]
    fn pad_parameters_pack_the_pad_above_the_index() {
        assert_eq!((synth::PAD_SHIFT, synth::INDEX_MASK), (10, 0x3FF));
        assert_eq!(synth::pad_param(0, synth::PAN), synth::PAN);
        let id = synth::pad_param(3, synth::osc(2, synth::OSC_ENV_DECAY_S));
        assert_eq!(id >> synth::PAD_SHIFT, 3);
        assert_eq!(id & synth::INDEX_MASK, 0x126);
    }

    #[test]
    fn strip_and_insert_constructors_pack_the_fields() {
        let all = [
            ParamId::track_strip(3, strip::TRIM_DB),
            ParamId::return_strip(2, strip::PAN),
            ParamId::track_insert(63, 7, 0x12),
            ParamId::return_insert(7, 0, insert::BYPASS),
            ParamId::master_insert(4, 1),
        ];
        let fields = all.map(|id| (id.kind(), id.slot(), id.insert(), id.param()));
        assert_eq!(
            fields,
            [
                (Some(ParamKind::TrackStrip), 3, NO_INSERT, 1),
                (Some(ParamKind::ReturnStrip), 2, NO_INSERT, 2),
                (Some(ParamKind::TrackStrip), 63, 7, 0x12),
                (Some(ParamKind::ReturnStrip), 7, 0, 0x8000),
                (Some(ParamKind::Master), 0, 4, 1),
            ]
        );
    }

    #[test]
    fn strip_param_ids_are_pinned_and_send_ranges_fit() {
        let table = [
            strip::FADER_DB,
            strip::TRIM_DB,
            strip::PAN,
            strip::SEND_LEVEL_DB_BASE,
            strip::SEND_PRE_BASE,
            strip::LIMITER_CEILING_DB,
            strip::LIMITER_RELEASE_MS,
        ];
        assert_eq!(table, [0, 1, 2, 0x10, 0x20, 0x30, 0x31]);
        let sends = u16::try_from(MAX_RETURNS).unwrap();
        assert!(strip::SEND_LEVEL_DB_BASE + sends <= strip::SEND_PRE_BASE);
        assert!(strip::SEND_PRE_BASE + sends <= strip::LIMITER_CEILING_DB);
    }

    #[test]
    fn unknown_kind_bits() {
        assert_eq!(ParamId(0xF000_0000).kind(), None);
    }
}
