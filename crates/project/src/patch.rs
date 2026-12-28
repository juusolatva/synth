//! The serde patch model (PLAN.md 3.7). Preset files are in `preset`.
//!
//! The model keeps its own enums so `project` does not depend on `dsp`; the
//! engine maps them in `compile_patch`. Every struct is `#[serde(default)]`
//! and none denies unknown fields, so hand-written and newer files load.

mod chain;
mod depth;
mod preset;
mod string;

use serde::{Deserialize, Serialize};

pub use chain::{CHAIN_FORMAT, CHAIN_VERSION, Chain, ChainError};
pub use depth::{LfoSync, ModDest, ModSlot, ModSlots, ModSource, UnisonSpec};
pub use preset::{
    PATCH_FORMAT, PATCH_VERSION, Preset, PresetError, PresetFile, preset_from_ron, preset_to_ron,
    presets, same_chain,
};
pub use string::StringSpec;

use crate::ids::PatchId;

/// Oscillator shape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Wave {
    Sine,
    Triangle,
    #[default]
    Saw,
    Square,
}

/// Filter response.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterMode {
    #[default]
    LowPass,
    HighPass,
    BandPass,
    Notch,
}

/// LFO shape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LfoWave {
    #[default]
    Sine,
    Triangle,
    Saw,
    Square,
    SampleAndHold,
}

/// Noise colour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoiseKind {
    #[default]
    White,
    Pink,
}

/// Whether `value` is its type's default, so it is not written to a file.
fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// The patch-level pitch envelope: a one-shot drop of all oscillators.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PitchEnvSpec {
    /// Semitones added at note-on, -48..=48 (0 = off).
    pub amount_semis: f32,
    /// Time to -60 dB of the amount, 0.001..=4 s.
    pub decay_s: f32,
}

impl Default for PitchEnvSpec {
    fn default() -> Self {
        Self {
            amount_semis: 0.0,
            decay_s: 0.05,
        }
    }
}

/// A one-shot decay of one source's level. It ignores note-off.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LevelEnvSpec {
    /// 0 = off, else 0.001..=30 s.
    pub decay_s: f32,
}

/// The noise's level envelope: a [`LevelEnvSpec`] that can stay at full
/// level before it decays.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoiseEnvSpec {
    /// 0 = off, else 0.001..=30 s.
    pub decay_s: f32,
    /// Time at full level between the attack and the decay: 0 = none, else
    /// 0.001..=4 s. No effect while the decay is off.
    #[serde(skip_serializing_if = "is_default")]
    pub hold_s: f32,
    /// Time the noise takes to reach full level: 0 = the shortest attack
    /// (1 ms), else 0.001..=1 s. The hold follows it. No effect while the
    /// decay is off.
    #[serde(skip_serializing_if = "is_default")]
    pub attack_s: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OscSpec {
    pub wave: Wave,
    /// Linear 0..1.
    pub level: f32,
    pub semis: f32,
    pub cents: f32,
    pub pulse_width: f32,
    /// 0 = off, else 10..=20000 Hz whatever the note.
    #[serde(skip_serializing_if = "is_default")]
    pub fixed_freq_hz: f32,
    #[serde(skip_serializing_if = "is_default")]
    pub level_env: LevelEnvSpec,
    #[serde(skip_serializing_if = "is_default")]
    pub unison: UnisonSpec,
}

impl Default for OscSpec {
    fn default() -> Self {
        Self {
            wave: Wave::Saw,
            level: 0.0,
            semis: 0.0,
            cents: 0.0,
            pulse_width: 0.5,
            fixed_freq_hz: 0.0,
            level_env: LevelEnvSpec::default(),
            unison: UnisonSpec::default(),
        }
    }
}

/// The rate of [`NoiseSpec::fm_depth`] unless set.
pub const DEFAULT_NOISE_FM_RATE_HZ: f32 = 300.0;

// `serde` passes the field by reference.
fn is_default_fm_rate(rate_hz: &f32) -> bool {
    *rate_hz == DEFAULT_NOISE_FM_RATE_HZ
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoiseSpec {
    pub kind: NoiseKind,
    /// Linear 0..1.
    pub level: f32,
    #[serde(skip_serializing_if = "is_default")]
    pub level_env: NoiseEnvSpec,
    /// Noise modulating the pitch of the oscillators: the RMS deviation as a
    /// fraction of each frequency, 0..=0.5 (0 = off). Works at any `level`.
    #[serde(skip_serializing_if = "is_default")]
    pub fm_depth: f32,
    /// Corner of the low-pass on that noise, 10..=5000 Hz.
    #[serde(skip_serializing_if = "is_default_fm_rate")]
    pub fm_rate_hz: f32,
}

impl Default for NoiseSpec {
    fn default() -> Self {
        Self {
            kind: NoiseKind::default(),
            level: 0.0,
            level_env: NoiseEnvSpec::default(),
            fm_depth: 0.0,
            fm_rate_hz: DEFAULT_NOISE_FM_RATE_HZ,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilterSpec {
    pub mode: FilterMode,
    pub cutoff_hz: f32,
    pub resonance: f32,
    pub keytrack: f32,
    pub drive: f32,
}

impl Default for FilterSpec {
    fn default() -> Self {
        Self {
            mode: FilterMode::LowPass,
            cutoff_hz: 2000.0,
            resonance: 0.2,
            keytrack: 0.5,
            drive: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdsrSpec {
    pub attack_s: f32,
    pub decay_s: f32,
    pub sustain: f32,
    pub release_s: f32,
}

impl Default for AdsrSpec {
    /// The default amplitude envelope.
    fn default() -> Self {
        Self {
            attack_s: 0.005,
            decay_s: 0.3,
            sustain: 0.6,
            release_s: 0.25,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LfoSpec {
    pub wave: LfoWave,
    pub rate_hz: f32,
    /// Restart the phase on every note-on.
    pub retrigger: bool,
    pub fade_s: f32,
    /// A tempo-synced LFO takes its rate from the note length and ignores
    /// `rate_hz`.
    #[serde(skip_serializing_if = "is_default")]
    pub sync: LfoSync,
}

impl Default for LfoSpec {
    fn default() -> Self {
        Self {
            wave: LfoWave::Sine,
            rate_hz: 5.0,
            retrigger: false,
            fade_s: 0.0,
            sync: LfoSync::Off,
        }
    }
}

/// The fixed modulation routings, in the destination's own unit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FixedRouting {
    pub filter_env_oct: f32,
    pub lfo_to_pitch_semis: f32,
    pub lfo_to_cutoff_oct: f32,
    pub lfo_to_amp: f32,
    pub lfo_to_pw: f32,
    pub vel_to_cutoff_oct: f32,
}

impl Default for FixedRouting {
    fn default() -> Self {
        Self {
            filter_env_oct: 2.0,
            lfo_to_pitch_semis: 0.0,
            lfo_to_cutoff_oct: 0.0,
            lfo_to_amp: 0.0,
            lfo_to_pw: 0.0,
            vel_to_cutoff_oct: 1.0,
        }
    }
}

/// What makes a patch's sound.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SoundModel {
    /// The oscillators, noise and filter that the rest of the patch describes.
    #[default]
    Synth,
    /// The built-in ride cymbal. Of the rest of the patch only the velocity
    /// sensitivity, pan and trim act on it.
    Ride,
    /// A calculated plucked string in place of the three oscillators, set by
    /// [`PatchSpec::string`]. The rest of the patch works on it as before.
    String,
    /// The built-in crash cymbal, calculated ahead of playing. The same
    /// settings act on it as on the ride.
    Crash,
}

impl SoundModel {
    /// Whether this is a built-in cymbal, which has no voices, envelopes or
    /// filter for the rest of the patch to work on.
    #[must_use]
    pub fn is_cymbal(self) -> bool {
        matches!(self, Self::Ride | Self::Crash)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PatchSpec {
    /// Project-local; 0 in preset files, reassigned on import.
    pub id: PatchId,
    pub name: String,
    #[serde(skip_serializing_if = "is_default")]
    pub model: SoundModel,
    /// 1..=16; 1 is mono.
    pub voices: u8,
    pub legato: bool,
    pub glide_ms: f32,
    /// 1..=3 used; the engine pads to 3 with silent oscillators.
    pub oscs: Vec<OscSpec>,
    pub noise: NoiseSpec,
    pub filter: FilterSpec,
    pub amp_env: AdsrSpec,
    pub filter_env: AdsrSpec,
    pub lfo: LfoSpec,
    pub routing: FixedRouting,
    pub pan: f32,
    pub vel_sens: f32,
    pub trim_db: f32,
    #[serde(skip_serializing_if = "is_default")]
    pub pitch_env: PitchEnvSpec,
    /// Stereo spread of the unison copies of every oscillator, 0..=1.
    #[serde(skip_serializing_if = "is_default_spread")]
    pub unison_spread: f32,
    /// The second LFO; it acts only through `mods`.
    #[serde(skip_serializing_if = "is_default")]
    pub lfo2: LfoSpec,
    /// The mod envelope; it acts only through `mods`.
    #[serde(skip_serializing_if = "is_default")]
    pub mod_env: AdsrSpec,
    /// The mod slots, added after the fixed routings.
    #[serde(skip_serializing_if = "is_default")]
    pub mods: ModSlots,
    /// The string of a [`SoundModel::String`] sound. Others keep it unheard.
    #[serde(skip_serializing_if = "is_default")]
    pub string: StringSpec,
}

/// The [`PatchSpec::unison_spread`] unless set.
pub const DEFAULT_UNISON_SPREAD: f32 = 0.5;

// `serde` passes the field by reference.
fn is_default_spread(spread: &f32) -> bool {
    *spread == DEFAULT_UNISON_SPREAD
}

impl PatchSpec {
    /// Whether any percussion field is off its default, which needs project
    /// file version 2 (PLAN.md 7.1).
    #[must_use]
    pub fn uses_percussion(&self) -> bool {
        !is_default(&self.pitch_env)
            || !is_default(&self.noise.level_env)
            || !is_default(&self.noise.fm_depth)
            || !is_default_fm_rate(&self.noise.fm_rate_hz)
            || self
                .oscs
                .iter()
                .any(|o| !is_default(&o.fixed_freq_hz) || !is_default(&o.level_env))
    }

    /// Whether unison, pink noise, LFO sync, LFO 2, the mod envelope or a
    /// mod slot is off its default, which needs project file version 5.
    #[must_use]
    pub fn uses_depth(&self) -> bool {
        self.oscs.iter().any(|o| !is_default(&o.unison))
            || !is_default_spread(&self.unison_spread)
            || !is_default(&self.noise.kind)
            || !is_default(&self.lfo.sync)
            || !is_default(&self.lfo2)
            || !is_default(&self.mod_env)
            || !is_default(&self.mods)
    }

    /// Whether the patch is a string or keeps a string that is not the
    /// default, which an older build would drop: project file version 9 and
    /// preset version 3.
    #[must_use]
    pub fn uses_string(&self) -> bool {
        self.model == SoundModel::String || !is_default(&self.string)
    }

    /// Whether the patch is a crash, which an older build cannot parse:
    /// project file version 10 and preset version 4.
    #[must_use]
    pub fn uses_crash(&self) -> bool {
        self.model == SoundModel::Crash
    }
}

impl Default for PatchSpec {
    /// The same sound as the engine's `SynthPatch::default()`: a detuned
    /// two-saw lead with a square sub an octave down.
    fn default() -> Self {
        Self {
            id: PatchId(0),
            name: "Init".to_string(),
            model: SoundModel::Synth,
            voices: 16,
            legato: false,
            glide_ms: 0.0,
            oscs: vec![
                OscSpec {
                    level: 0.5,
                    cents: -7.0,
                    ..OscSpec::default()
                },
                OscSpec {
                    level: 0.5,
                    cents: 7.0,
                    ..OscSpec::default()
                },
                OscSpec {
                    wave: Wave::Square,
                    level: 0.3,
                    semis: -12.0,
                    ..OscSpec::default()
                },
            ],
            noise: NoiseSpec::default(),
            filter: FilterSpec::default(),
            amp_env: AdsrSpec::default(),
            filter_env: AdsrSpec {
                attack_s: 0.005,
                decay_s: 0.4,
                sustain: 0.3,
                release_s: 0.3,
            },
            lfo: LfoSpec::default(),
            routing: FixedRouting::default(),
            pan: 0.0,
            vel_sens: 0.6,
            trim_db: -3.0,
            pitch_env: PitchEnvSpec::default(),
            unison_spread: DEFAULT_UNISON_SPREAD,
            lfo2: LfoSpec::default(),
            mod_env: AdsrSpec::default(),
            mods: ModSlots::default(),
            string: StringSpec::default(),
        }
    }
}
