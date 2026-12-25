//! The serde patch model and the preset file format (PLAN.md 3.7, 7.1).
//!
//! The model keeps its own enums so `project` does not depend on `dsp`; the
//! engine maps them in `compile_patch`. Every struct is `#[serde(default)]`
//! and none denies unknown fields, so hand-written and newer files load.

mod depth;

use serde::{Deserialize, Serialize};

pub use depth::{LfoSync, ModDest, ModSlot, ModSlots, ModSource, UnisonSpec};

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
        }
    }
}

/// The `format` value of a preset file.
pub const PATCH_FORMAT: &str = "synth-patch";
/// The preset file version this build writes and the newest it reads.
pub const PATCH_VERSION: u32 = 1;

/// A preset file: a small header around one patch.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetFile {
    pub format: String,
    pub version: u32,
    pub patch: PatchSpec,
}

/// The first thing read from a preset: serde skips every other field, so a
/// newer preset with an unknown `patch` shape still reports `TooNew`. It is
/// named `PresetFile` so a hand-written file that spells the outer struct
/// name is accepted (ron checks the name).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, rename = "PresetFile")]
struct PresetHeader {
    format: String,
    version: u32,
}

/// Why a preset could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetError {
    /// Not valid RON for a preset; the message includes the position.
    Parse(String),
    /// The `format` field is missing or not [`PATCH_FORMAT`] (carries what was found).
    WrongFormat(String),
    /// Written by a newer version of the app (carries that version).
    TooNew(u32),
}

impl std::fmt::Display for PresetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse(msg) => write!(f, "cannot parse preset: {msg}"),
            Self::WrongFormat(found) if found.is_empty() => {
                write!(f, "not a preset file (no format field)")
            }
            Self::WrongFormat(found) => {
                write!(
                    f,
                    "not a preset file (format \"{found}\", expected \"{PATCH_FORMAT}\")"
                )
            }
            Self::TooNew(v) => write!(
                f,
                "preset version {v} is newer than this app supports ({PATCH_VERSION})"
            ),
        }
    }
}

impl std::error::Error for PresetError {}

/// Pretty printing for preset files. `depth_limit(3)` puts each oscillator on
/// its own line (a smaller limit joins the whole list on one line, a larger
/// one splits every oscillator into fields) and spreads the other sub-structs
/// one field per line, which reads well and diffs well. `struct_names` stays
/// off: the file is shorter and the type is known from its position.
/// `compact_structs` is not used (it would collapse the whole file).
fn preset_config() -> ron::ser::PrettyConfig {
    ron::ser::PrettyConfig::new().depth_limit(3)
}

/// Writes `patch` as a preset file (id forced to 0, ends with a newline).
#[must_use]
pub fn preset_to_ron(patch: &PatchSpec) -> String {
    let file = PresetFile {
        format: PATCH_FORMAT.to_string(),
        version: PATCH_VERSION,
        patch: PatchSpec {
            id: PatchId(0),
            ..patch.clone()
        },
    };
    let mut text =
        ron::ser::to_string_pretty(&file, preset_config()).expect("a PresetFile always serializes");
    text.push('\n');
    text
}

/// Reads a preset file (a leading UTF-8 byte order mark is ignored). Only the
/// header is parsed first: the format must be [`PATCH_FORMAT`]; a missing or 0
/// version counts as 1; a newer one is [`PresetError::TooNew`], whatever the
/// rest of the file looks like. The patch is not clamped (the engine's
/// `compile_patch` does that) and its id is 0.
pub fn preset_from_ron(text: &str) -> Result<PatchSpec, PresetError> {
    let parse = |e: ron::error::SpannedError| PresetError::Parse(e.to_string());
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let header: PresetHeader = ron::from_str(text).map_err(parse)?;
    if header.format != PATCH_FORMAT {
        return Err(PresetError::WrongFormat(header.format));
    }
    if header.version > PATCH_VERSION {
        return Err(PresetError::TooNew(header.version));
    }
    let file: PresetFile = ron::from_str(text).map_err(parse)?;
    Ok(PatchSpec {
        id: PatchId(0),
        ..file.patch
    })
}

/// The factory presets, embedded at build time.
pub mod presets {
    use super::{PatchSpec, preset_from_ron};
    use crate::model::PadSpec;

    /// `(file stem, RON text)` of each factory preset, in menu order.
    pub const FACTORY: [(&str, &str); 15] = [
        (
            "sub-pluck-bass",
            include_str!("../../../presets/sub-pluck-bass.ron"),
        ),
        ("saw-lead", include_str!("../../../presets/saw-lead.ron")),
        ("warm-pad", include_str!("../../../presets/warm-pad.ron")),
        ("wide-lead", include_str!("../../../presets/wide-lead.ron")),
        (
            "hollow-lead",
            include_str!("../../../presets/hollow-lead.ron"),
        ),
        (
            "wobble-bass",
            include_str!("../../../presets/wobble-bass.ron"),
        ),
        (
            "growl-bass",
            include_str!("../../../presets/growl-bass.ron"),
        ),
        ("drift-pad", include_str!("../../../presets/drift-pad.ron")),
        (
            "breath-pad",
            include_str!("../../../presets/breath-pad.ron"),
        ),
        ("kick", include_str!("../../../presets/kick.ron")),
        ("snare", include_str!("../../../presets/snare.ron")),
        (
            "closed-hi-hat",
            include_str!("../../../presets/closed-hi-hat.ron"),
        ),
        (
            "open-hi-hat",
            include_str!("../../../presets/open-hi-hat.ron"),
        ),
        ("crash", include_str!("../../../presets/crash.ron")),
        ("ride", include_str!("../../../presets/ride.ron")),
    ];

    /// The name of the factory drum kit.
    pub const BASIC_KIT_NAME: &str = "Basic Kit";

    /// `(file stem, note, choke group)` of each pad of the factory kit, by note.
    const BASIC_KIT: [(&str, u8, u8); 6] = [
        ("kick", 36, 0),
        ("snare", 38, 0),
        ("closed-hi-hat", 42, 1),
        ("open-hi-hat", 46, 1),
        ("crash", 49, 0),
        ("ride", 51, 0),
    ];

    /// The pads of the factory kit with the preset each plays. A pad's `source`
    /// is a placeholder: the caller adds each preset to the project under a new
    /// id and names that id in the pad.
    #[must_use]
    pub fn basic_kit() -> Vec<(PadSpec, PatchSpec)> {
        let presets = factory();
        BASIC_KIT
            .iter()
            .map(|&(stem, note, choke)| {
                let at = FACTORY.iter().position(|(s, _)| *s == stem);
                let patch = at.and_then(|i| presets.get(i)).cloned();
                let pad = PadSpec {
                    note,
                    choke,
                    ..PadSpec::default()
                };
                (pad, patch.expect("the factory kit names factory presets"))
            })
            .collect()
    }

    /// The factory presets, parsed. Panics only if an embedded file is
    /// broken, which a test guards against.
    #[must_use]
    pub fn factory() -> Vec<PatchSpec> {
        FACTORY
            .iter()
            .map(|(stem, text)| {
                preset_from_ron(text)
                    .unwrap_or_else(|e| panic!("factory preset {stem} is broken: {e}"))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn busy_noise() -> NoiseSpec {
        NoiseSpec {
            kind: NoiseKind::White,
            level: 0.1,
            level_env: NoiseEnvSpec {
                decay_s: 0.2,
                hold_s: 0.03,
                attack_s: 0.04,
            },
            fm_depth: 0.2,
            fm_rate_hz: 450.0,
        }
    }

    fn busy_osc(wave: Wave, k: f32) -> OscSpec {
        OscSpec {
            wave,
            level: 0.1 + k,
            semis: 7.0 + k,
            cents: -3.3 - k,
            pulse_width: 0.15 + k / 10.0,
            unison: UnisonSpec {
                voices: 7,
                detune_cents: 22.0 + k,
            },
            ..OscSpec::default()
        }
    }

    /// The patch-wide fields of unison and the mod slots, all off default.
    fn busy_depth() -> PatchSpec {
        PatchSpec {
            unison_spread: 0.8,
            lfo2: LfoSpec {
                rate_hz: 0.3,
                sync: LfoSync::N1_16T,
                ..LfoSpec::default()
            },
            mod_env: AdsrSpec {
                sustain: 0.0,
                ..AdsrSpec::default()
            },
            mods: busy_mods(),
            ..PatchSpec::default()
        }
    }

    fn busy() -> PatchSpec {
        PatchSpec {
            id: PatchId(0),
            name: "Busy \"quoted\" \u{e4}".to_string(),
            voices: 5,
            legato: true,
            glide_ms: 123.4,
            oscs: vec![
                busy_osc(Wave::Sine, 0.0),
                busy_osc(Wave::Triangle, 0.1),
                busy_osc(Wave::Square, 0.2),
                busy_osc(Wave::Saw, 0.3),
            ],
            noise: busy_noise(),
            filter: FilterSpec {
                mode: FilterMode::Notch,
                cutoff_hz: 1234.5,
                resonance: 0.7,
                keytrack: 0.9,
                drive: 0.3,
            },
            amp_env: AdsrSpec {
                attack_s: 0.1,
                decay_s: 0.7,
                sustain: 0.2,
                release_s: 1.3,
            },
            filter_env: AdsrSpec {
                attack_s: 0.3,
                decay_s: 0.9,
                sustain: 0.1,
                release_s: 2.1,
            },
            lfo: LfoSpec {
                wave: LfoWave::SampleAndHold,
                rate_hz: 7.7,
                retrigger: true,
                fade_s: 0.6,
                sync: LfoSync::N1_4D,
            },
            routing: FixedRouting {
                filter_env_oct: -1.1,
                lfo_to_pitch_semis: 0.3,
                lfo_to_cutoff_oct: 0.7,
                lfo_to_amp: 0.2,
                lfo_to_pw: 0.1,
                vel_to_cutoff_oct: -0.4,
            },
            pan: -0.3,
            vel_sens: 0.1,
            trim_db: -7.7,
            pitch_env: PitchEnvSpec {
                amount_semis: 12.0,
                decay_s: 0.08,
            },
            ..busy_depth()
        }
    }

    /// A slot in use and one with only an amount, with a gap between.
    fn busy_mods() -> ModSlots {
        let mut mods = ModSlots::default();
        mods.0[0] = ModSlot {
            from: ModSource::Lfo2,
            to: ModDest::Cutoff,
            amount: -0.25,
            via: ModSource::Velocity,
        };
        mods.0[2].amount = 0.5;
        mods
    }

    #[test]
    fn round_trips_default_and_busy() {
        for p in [PatchSpec::default(), busy()] {
            let text = preset_to_ron(&p);
            assert!(text.ends_with(")\n"));
            assert_eq!(preset_from_ron(&text).unwrap(), p);
        }
    }

    #[test]
    fn id_is_forced_to_zero_both_ways() {
        let p = PatchSpec {
            id: PatchId(9),
            ..PatchSpec::default()
        };
        let text = preset_to_ron(&p);
        assert!(text.contains("id: 0"));
        let loaded = preset_from_ron(&text.replace("id: 0", "id: 5")).unwrap();
        assert_eq!(loaded.id, PatchId(0));
    }

    #[test]
    fn each_oscillator_is_on_one_line() {
        let text = preset_to_ron(&busy());
        let lines = text.lines().filter(|l| l.contains("pulse_width")).count();
        assert_eq!(lines, 4);
    }

    #[test]
    fn minimal_hand_written_preset() {
        let text = r#"(format: "synth-patch", version: 1, patch: (name: "x", oscs: [(wave: Square, level: 1.0)]))"#;
        let p = preset_from_ron(text).unwrap();
        let d = PatchSpec::default();
        assert_eq!(p.name, "x");
        assert_eq!(p.oscs.len(), 1);
        assert_eq!(p.oscs[0].wave, Wave::Square);
        assert_eq!(p.oscs[0].level, 1.0);
        assert_eq!(p.oscs[0].pulse_width, 0.5);
        assert_eq!(p.filter, d.filter);
        assert_eq!(p.amp_env, d.amp_env);
        assert_eq!(p.trim_db, d.trim_db);
    }

    #[test]
    fn unknown_fields_and_comments_are_accepted() {
        let text = r#"
            // a comment
            (
                format: "synth-patch", /* block */
                version: 1,
                future: (a: 1),
                patch: (name: "y", mystery: 3, filter: (cutoff_hz: 500.0, slope: 24)),
            )"#;
        let p = preset_from_ron(text).unwrap();
        assert_eq!(p.name, "y");
        assert_eq!(p.filter.cutoff_hz, 500.0);
    }

    #[test]
    fn missing_version_counts_as_one() {
        let p = preset_from_ron(r#"(format: "synth-patch", patch: (name: "z"))"#).unwrap();
        assert_eq!(p.name, "z");
    }

    #[test]
    fn rejects_wrong_format_too_new_and_garbage() {
        assert_eq!(
            preset_from_ron(r#"(format: "synth-song", version: 1)"#),
            Err(PresetError::WrongFormat("synth-song".to_string()))
        );
        assert_eq!(
            preset_from_ron(r#"(patch: (name: "x"))"#),
            Err(PresetError::WrongFormat(String::new()))
        );
        assert_eq!(
            preset_from_ron(r#"(format: "synth-patch", version: 2)"#),
            Err(PresetError::TooNew(2))
        );
        for junk in [
            "",
            "not ron at all",
            "(",
            "((((",
            "[1, 2",
            "\u{0}\u{1}",
            r#"(format: "synth-patch", patch: 5)"#,
        ] {
            assert!(
                matches!(preset_from_ron(junk), Err(PresetError::Parse(_))),
                "{junk:?}"
            );
        }
        let msg = preset_from_ron("(format: )").unwrap_err().to_string();
        assert!(msg.contains("cannot parse preset"));
    }

    #[test]
    fn newer_preset_with_an_unknown_shape_is_too_new_not_a_parse_error() {
        let text = r#"(format: "synth-patch", version: 2, patch: (voices: "many", oscs: 5))"#;
        assert_eq!(preset_from_ron(text), Err(PresetError::TooNew(2)));
    }

    #[test]
    fn byte_order_mark_and_outer_struct_name_are_accepted() {
        let text = preset_to_ron(&PatchSpec::default());
        let bom = format!("\u{feff}{text}");
        assert_eq!(preset_from_ron(&bom), preset_from_ron(&text));
        let named = text.replacen('(', "PresetFile(", 1);
        assert_eq!(preset_from_ron(&named), preset_from_ron(&text));
        assert!(preset_from_ron(&named).is_ok());
    }

    #[test]
    fn deep_nesting_does_not_panic() {
        let deep = format!("{}{}", "(".repeat(5000), ")".repeat(5000));
        assert!(preset_from_ron(&deep).is_err());
    }

    #[test]
    fn factory_presets_are_canonical() {
        let names = [
            "Sub Pluck Bass",
            "Saw Lead",
            "Warm Pad",
            "Wide Lead",
            "Hollow Lead",
            "Wobble Bass",
            "Growl Bass",
            "Drift Pad",
            "Breath Pad",
            "Kick",
            "Snare",
            "Closed Hi-hat",
            "Open Hi-hat",
            "Crash",
            "Ride",
        ];
        let loaded = presets::factory();
        assert_eq!(loaded.len(), names.len());
        for (((stem, text), patch), name) in presets::FACTORY.iter().zip(&loaded).zip(names) {
            assert_eq!(patch.name, name);
            assert_eq!(preset_to_ron(patch), *text, "{stem} is not canonical");
        }
    }
}
