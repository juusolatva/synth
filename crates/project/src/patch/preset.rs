//! The preset file format (PLAN.md 3.7, 7.1) and the factory presets.
//!
//! A preset is a patch and, optionally, the effects of its instrument channel.

use serde::{Deserialize, Serialize};

use super::PatchSpec;
use crate::effect_param::param_descs;
use crate::ids::{MAX_CHANNEL_INSERTS, PatchId, synth};
use crate::model::InsertModel;
use crate::validate::clamp_insert;

/// The `format` value of a preset file.
pub const PATCH_FORMAT: &str = "synth-patch";
/// The newest preset file version this build reads and writes. A preset is
/// written as the oldest version that can hold it, so older builds read it.
pub const PATCH_VERSION: u32 = VERSION_WITH_CRASH;
/// The version written for a preset without effects, a string or a crash.
const VERSION_WITHOUT_EFFECTS: u32 = 1;
/// The version written for a preset with effects and no string or crash.
const VERSION_WITH_EFFECTS: u32 = 2;
/// The version written for a preset that [`PatchSpec::uses_string`].
const VERSION_WITH_STRING: u32 = 3;
/// The version written for a preset that [`PatchSpec::uses_crash`].
const VERSION_WITH_CRASH: u32 = 4;

/// A preset file: a small header around one patch and its effects.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetFile {
    pub format: String,
    pub version: u32,
    pub patch: PatchSpec,
    /// Channel inserts, in order. Not written when there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<InsertModel>,
}

/// A sound as a preset gives it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Preset {
    pub patch: PatchSpec,
    /// The effects of the sound's instrument channel: at most
    /// [`MAX_CHANNEL_INSERTS`], without sidechains or lanes.
    pub effects: Vec<InsertModel>,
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
    /// The effects are not ones a channel takes (carries what is wrong).
    Effects(String),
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
            Self::Effects(why) => write!(f, "preset effects: {why}"),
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

impl Preset {
    /// Writes the preset file (patch id forced to 0, ends with a newline). The
    /// version is 4 for a crash, else 3 for a string, else 2 with effects and
    /// 1 without, so an older build refuses as too new a preset whose sound it
    /// cannot read or whose string or effects it would drop.
    #[must_use]
    pub fn to_ron(&self) -> String {
        let version = if self.patch.uses_crash() {
            VERSION_WITH_CRASH
        } else if self.patch.uses_string() {
            VERSION_WITH_STRING
        } else if self.effects.is_empty() {
            VERSION_WITHOUT_EFFECTS
        } else {
            VERSION_WITH_EFFECTS
        };
        let file = PresetFile {
            format: PATCH_FORMAT.to_string(),
            version,
            patch: PatchSpec {
                id: PatchId(0),
                ..self.patch.clone()
            },
            effects: self.effects.clone(),
        };
        let mut text = ron::ser::to_string_pretty(&file, preset_config())
            .expect("a PresetFile always serializes");
        text.push('\n');
        text
    }

    /// The preset as reading its file gives it, with the patch clamped as an
    /// edit clamps it: id 0, every known value in its range, and none of the
    /// oscillators past the last one that sounds, whose values no edit clamps.
    pub fn normalized(self) -> Result<Self, PresetError> {
        let mut patch = PatchSpec {
            id: PatchId(0),
            ..self.patch
        };
        patch.oscs.truncate(usize::from(synth::OSCS));
        patch.clamp_params();
        Ok(Self {
            patch,
            effects: checked_effects(self.effects)?,
        })
    }

    /// Reads a preset file (a leading UTF-8 byte order mark is ignored). Only
    /// the header is parsed first: the format must be [`PATCH_FORMAT`]; a
    /// missing or 0 version counts as 1; a newer one is
    /// [`PresetError::TooNew`], whatever the rest of the file looks like.
    /// Effects are read at any version up to that, and their known values are
    /// clamped. The patch is not clamped (the engine's `compile_patch` does
    /// that) and its id is 0.
    pub fn from_ron(text: &str) -> Result<Self, PresetError> {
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
        Ok(Self {
            patch: PatchSpec {
                id: PatchId(0),
                ..file.patch
            },
            effects: checked_effects(file.effects)?,
        })
    }
}

/// Refuses effects a channel does not take, and clamps the others.
pub(super) fn checked_effects(effects: Vec<InsertModel>) -> Result<Vec<InsertModel>, PresetError> {
    let refusal = if effects.len() > MAX_CHANNEL_INSERTS {
        format!("at most {MAX_CHANNEL_INSERTS} are supported")
    } else if effects.iter().any(|e| e.sidechain.is_some()) {
        "a preset effect takes no sidechain".to_string()
    } else if effects.iter().any(|e| !e.automation.is_empty()) {
        "a preset effect takes no automation".to_string()
    } else {
        return Ok(effects.into_iter().map(clamped).collect());
    };
    Err(PresetError::Effects(refusal))
}

/// `effect` with non-finite values dropped and known ones in their ranges.
fn clamped(mut effect: InsertModel) -> InsertModel {
    clamp_insert(&mut effect);
    for d in param_descs(effect.kind) {
        if let Some(value) = effect.params.get_mut(d.key) {
            *value = d.clamp(*value);
        }
    }
    effect
}

/// `effect` with every parameter it leaves out at its default.
fn filled(effect: &InsertModel) -> InsertModel {
    let mut full = effect.clone();
    for d in param_descs(full.kind) {
        full.params.entry(d.key.to_string()).or_insert(d.default);
    }
    full
}

/// Whether two effect chains are set the same: the same effects in the same
/// order with the same bypass and values, a value left out being the default.
#[must_use]
pub fn same_chain(a: &[InsertModel], b: &[InsertModel]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| filled(a) == filled(b))
}

/// Writes `patch` as a preset file without effects (see [`Preset::to_ron`]).
#[must_use]
pub fn preset_to_ron(patch: &PatchSpec) -> String {
    Preset {
        patch: patch.clone(),
        effects: Vec::new(),
    }
    .to_ron()
}

/// The patch of a preset file, leaving out its effects (see
/// [`Preset::from_ron`]).
pub fn preset_from_ron(text: &str) -> Result<PatchSpec, PresetError> {
    Preset::from_ron(text).map(|preset| preset.patch)
}

/// The factory presets, embedded at build time.
pub mod presets {
    use super::{PatchSpec, Preset};
    use crate::model::PadSpec;

    /// `(file stem, RON text)` of each factory preset, in menu order.
    pub const FACTORY: [(&str, &str); 22] = [
        (
            "sub-pluck-bass",
            include_str!("../../../../presets/sub-pluck-bass.ron"),
        ),
        ("saw-lead", include_str!("../../../../presets/saw-lead.ron")),
        ("warm-pad", include_str!("../../../../presets/warm-pad.ron")),
        (
            "wide-lead",
            include_str!("../../../../presets/wide-lead.ron"),
        ),
        (
            "hollow-lead",
            include_str!("../../../../presets/hollow-lead.ron"),
        ),
        (
            "wobble-bass",
            include_str!("../../../../presets/wobble-bass.ron"),
        ),
        (
            "growl-bass",
            include_str!("../../../../presets/growl-bass.ron"),
        ),
        (
            "drift-pad",
            include_str!("../../../../presets/drift-pad.ron"),
        ),
        (
            "breath-pad",
            include_str!("../../../../presets/breath-pad.ron"),
        ),
        ("kick", include_str!("../../../../presets/kick.ron")),
        ("snare", include_str!("../../../../presets/snare.ron")),
        (
            "closed-hi-hat",
            include_str!("../../../../presets/closed-hi-hat.ron"),
        ),
        (
            "open-hi-hat",
            include_str!("../../../../presets/open-hi-hat.ron"),
        ),
        ("crash", include_str!("../../../../presets/crash.ron")),
        ("ride", include_str!("../../../../presets/ride.ron")),
        (
            "clean-guitar",
            include_str!("../../../../presets/clean-guitar.ron"),
        ),
        (
            "crunch-guitar",
            include_str!("../../../../presets/crunch-guitar.ron"),
        ),
        (
            "heavy-guitar",
            include_str!("../../../../presets/heavy-guitar.ron"),
        ),
        (
            "lead-guitar",
            include_str!("../../../../presets/lead-guitar.ron"),
        ),
        (
            "clean-string",
            include_str!("../../../../presets/clean-string.ron"),
        ),
        (
            "crunch-string",
            include_str!("../../../../presets/crunch-string.ron"),
        ),
        (
            "lead-string",
            include_str!("../../../../presets/lead-string.ron"),
        ),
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

    /// The factory presets, parsed, with their effects. Panics only if an
    /// embedded file is broken, which a test guards against.
    #[must_use]
    pub fn with_effects() -> Vec<Preset> {
        FACTORY
            .iter()
            .map(|(stem, text)| {
                Preset::from_ron(text)
                    .unwrap_or_else(|e| panic!("factory preset {stem} is broken: {e}"))
            })
            .collect()
    }

    /// The patches of the factory presets.
    #[must_use]
    pub fn factory() -> Vec<PatchSpec> {
        with_effects().into_iter().map(|p| p.patch).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch::{
        AdsrSpec, FilterMode, FilterSpec, FixedRouting, LfoSpec, LfoSync, LfoWave, ModDest,
        ModSlot, ModSlots, ModSource, NoiseEnvSpec, NoiseKind, NoiseSpec, OscSpec, PitchEnvSpec,
        UnisonSpec, Wave,
    };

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
            preset_from_ron(r#"(format: "synth-patch", version: 5)"#),
            Err(PresetError::TooNew(5))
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
        let text = r#"(format: "synth-patch", version: 5, patch: (voices: "many", oscs: 5))"#;
        assert_eq!(preset_from_ron(text), Err(PresetError::TooNew(5)));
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
            "Clean Guitar",
            "Crunch Guitar",
            "Heavy Guitar",
            "Lead Guitar",
            "Clean String",
            "Crunch String",
            "Lead String",
        ];
        let loaded = presets::with_effects();
        assert_eq!(loaded.len(), names.len());
        for (((stem, text), preset), name) in presets::FACTORY.iter().zip(&loaded).zip(names) {
            assert_eq!(preset.patch.name, name);
            assert_eq!(preset.to_ron(), *text, "{stem} is not canonical");
        }
    }

    mod effects;
}
