//! The synth parameter table (PLAN.md 3.7): one row per knob the Instrument
//! screen edits, with its section, unit, range, default and step sizes, plus
//! [`PatchSpec::get_param`] and [`PatchSpec::set_param`] over the same ids.
//!
//! Ids and values are the `ids::synth` ones, so an edit translates to a
//! `SetParam` without conversion. The one exception is glide: `PatchSpec`
//! keeps `glide_ms` and the row works in milliseconds too
//! ([`ParamUnit::StoredMs`]), so an edit and its inverse restore the exact
//! stored bits; [`PatchParamDesc::engine_value`] converts to the seconds the
//! engine takes. Other times are seconds here and shown in milliseconds by
//! the UI ([`ParamUnit::Ms`]). Ranges are literal because `project` cannot depend on
//! `engine`; an engine test walks [`PATCH_PARAMS`] and checks them against
//! `SynthPatch`. Fields without a `ParamId` (name, oscillator count) are not
//! in the table.

mod depth;
mod percussion;
mod string;

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::ids::PatchId;
use crate::ids::synth as p;
use crate::patch::{FilterMode, LfoWave, PatchSpec, SoundModel, Wave};

pub(crate) use string::STRING_ROWS;

/// The value of an `ids::synth` constant (so ids are not contiguous).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PatchParamId(pub u16);

impl PatchParamId {
    /// The undo coalesce key of a knob: one step per patch and parameter
    /// while it is turned. The key space `1 << 62` is disjoint from the
    /// velocity keys (`1 << 63`).
    #[must_use]
    pub fn coalesce_key(self, patch: PatchId) -> u64 {
        (1 << 62) | (u64::from(patch.0) << 16) | u64::from(self.0)
    }
}

/// Display order of the sections of a patch.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub enum Section {
    Global,
    /// The string that stands in for the oscillators.
    String,
    Osc,
    Filter,
    Env,
    Lfo,
    Lfo2,
    Mod,
    /// The mod slots, slot by slot.
    Matrix,
}

/// How steps and typed values map onto the range.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ParamScale {
    Linear,
    /// Steps are factors `2^x` (`coarse` and `fine` are in octaves).
    Log,
    /// Whole numbers.
    Stepped,
    /// 0 is off; other values are a log axis from `floor` to the maximum
    /// (steps are octaves). Stepping up from off goes to `on`.
    LogOrOff {
        floor: f32,
        on: f32,
    },
}

/// The [`ParamScale::LogOrOff`] rule: 0 or less (and NaN) is off (0), and a
/// value that is on lies in `on_range` (its floor to the row's maximum).
#[must_use]
pub fn log_or_off(value: f32, on_range: RangeInclusive<f32>) -> f32 {
    if value > 0.0 {
        value.clamp(*on_range.start(), *on_range.end())
    } else {
        0.0
    }
}

/// The unit a row is shown and typed in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ParamUnit {
    None,
    Hz,
    Db,
    /// Shown and typed in milliseconds; the value is in seconds.
    Ms,
    /// Shown, typed and stored in milliseconds (glide); the engine takes
    /// seconds, see [`PatchParamDesc::engine_value`].
    StoredMs,
    Semis,
    Octaves,
    Cents,
    /// Shown and typed x100; the value is a fraction.
    Percent,
    /// A whole number indexing the names.
    Choice(&'static [&'static str]),
    Toggle,
}

/// The bounds and default of a row.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Range {
    min: f32,
    max: f32,
    default: f32,
}

/// The coarse and fine step sizes of a row.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Steps {
    coarse: f32,
    fine: f32,
}

/// One row of the table. `min`, `max` and `default` are in `ids::synth` units.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PatchParamDesc {
    pub id: PatchParamId,
    /// `Some(i)` for the rows of oscillator `i`.
    pub osc: Option<u8>,
    pub section: Section,
    pub name: &'static str,
    pub unit: ParamUnit,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub scale: ParamScale,
    /// The step of the coarse keys (octaves for a log row).
    pub coarse: f32,
    /// The step of the fine keys (octaves for a log row).
    pub fine: f32,
}

impl PatchParamDesc {
    /// `value` clamped to the range, rounded for a stepped row; NaN takes the
    /// default.
    #[must_use]
    pub fn clamp(&self, value: f32) -> f32 {
        if let ParamScale::LogOrOff { floor, .. } = self.scale {
            return log_or_off(value, floor..=self.max);
        }
        if value.is_nan() {
            return self.default;
        }
        let v = value.clamp(self.min, self.max);
        if self.scale == ParamScale::Stepped {
            v.round()
        } else {
            v
        }
    }

    /// `value` of this row in the unit of the engine's `SetParam`: the same
    /// number, except for a [`ParamUnit::StoredMs`] row (seconds there).
    #[must_use]
    pub fn engine_value(&self, value: f32) -> f32 {
        match self.unit {
            ParamUnit::StoredMs => value / 1000.0,
            _ => value,
        }
    }

    const fn new(id: PatchParamId, section: Section, name: &'static str, unit: ParamUnit) -> Self {
        Self {
            id,
            osc: None,
            section,
            name,
            unit,
            min: 0.0,
            max: 1.0,
            default: 0.0,
            scale: ParamScale::Linear,
            coarse: 0.05,
            fine: 0.005,
        }
    }

    const fn on_osc(mut self, osc: u8) -> Self {
        self.osc = Some(osc);
        self
    }

    const fn log(mut self) -> Self {
        self.scale = ParamScale::Log;
        self
    }

    const fn stepped(mut self) -> Self {
        self.scale = ParamScale::Stepped;
        self
    }

    /// Sets the range and the default steps of the row's scale: a twentieth
    /// and a two-hundredth of the range, a third and a twelfth of an octave
    /// for a log row, 1 for a stepped row.
    const fn range(mut self, range: Range) -> Self {
        let Range { min, max, default } = range;
        self.min = min;
        self.max = max;
        self.default = default;
        (self.coarse, self.fine) = match self.scale {
            ParamScale::Linear => ((max - min) / 20.0, (max - min) / 200.0),
            ParamScale::Log => (1.0 / 3.0, 1.0 / 12.0),
            ParamScale::Stepped => (1.0, 1.0),
            ParamScale::LogOrOff { .. } => (0.25, 0.025),
        };
        self
    }

    const fn steps(mut self, steps: Steps) -> Self {
        self.coarse = steps.coarse;
        self.fine = steps.fine;
        self
    }
}

const WAVES: &[&str] = &["Sine", "Triangle", "Saw", "Square"];
const FILTER_MODES: &[&str] = &["LP", "HP", "BP", "Notch"];
const LFO_WAVES: &[&str] = &["Sine", "Triangle", "Saw", "Square", "S&H"];

/// A choice row over `names`, starting at `default`.
const fn choice(
    (id, section, name): (PatchParamId, Section, &'static str),
    names: &'static [&'static str],
    default: f32,
) -> PatchParamDesc {
    PatchParamDesc::new(id, section, name, ParamUnit::Choice(names))
        .stepped()
        .range(Range {
            min: 0.0,
            max: names.len() as f32 - 1.0,
            default,
        })
}

const fn toggle(id: PatchParamId, section: Section, name: &'static str) -> PatchParamDesc {
    PatchParamDesc::new(id, section, name, ParamUnit::Toggle)
        .stepped()
        .range(Range {
            min: 0.0,
            max: 1.0,
            default: 0.0,
        })
}

/// A time row in seconds (shown in ms), log-stepped.
const fn time(id: PatchParamId, name: &'static str, range: Range) -> PatchParamDesc {
    PatchParamDesc::new(id, Section::Env, name, ParamUnit::Ms)
        .log()
        .range(range)
}

/// The rows of oscillator `$i`.
macro_rules! osc_rows {
    ($i:literal, wave $wave:literal, level $level:literal, semis $semis:literal, cents $cents:literal) => {
        [
            choice(
                (PatchParamId(p::osc($i, p::OSC_WAVE)), Section::Osc, "Wave"),
                WAVES,
                $wave,
            )
            .on_osc($i),
            PatchParamDesc::new(
                PatchParamId(p::osc($i, p::OSC_LEVEL)),
                Section::Osc,
                "Level",
                ParamUnit::None,
            )
            .range(Range {
                min: 0.0,
                max: 1.0,
                default: $level,
            })
            .on_osc($i),
            PatchParamDesc::new(
                PatchParamId(p::osc($i, p::OSC_SEMIS)),
                Section::Osc,
                "Semis",
                ParamUnit::Semis,
            )
            .range(Range {
                min: -48.0,
                max: 48.0,
                default: $semis,
            })
            .steps(Steps {
                coarse: 1.0,
                fine: 0.1,
            })
            .on_osc($i),
            PatchParamDesc::new(
                PatchParamId(p::osc($i, p::OSC_CENTS)),
                Section::Osc,
                "Cents",
                ParamUnit::Cents,
            )
            .range(Range {
                min: -100.0,
                max: 100.0,
                default: $cents,
            })
            .steps(Steps {
                coarse: 5.0,
                fine: 1.0,
            })
            .on_osc($i),
            PatchParamDesc::new(
                PatchParamId(p::osc($i, p::OSC_PULSE_WIDTH)),
                Section::Osc,
                "Pulse width",
                ParamUnit::None,
            )
            .range(Range {
                min: 0.02,
                max: 0.98,
                default: 0.5,
            })
            .on_osc($i),
            percussion::fixed_freq($i),
            percussion::level_decay($i),
            depth::unison(PatchParamId(p::osc($i, p::OSC_UNISON))).on_osc($i),
            depth::uni_detune(PatchParamId(p::osc($i, p::OSC_UNI_DETUNE))).on_osc($i),
        ]
    };
}

const OSC_0: [PatchParamDesc; 9] = osc_rows!(0, wave 2.0, level 0.5, semis 0.0, cents -7.0);
const OSC_1: [PatchParamDesc; 9] = osc_rows!(1, wave 2.0, level 0.5, semis 0.0, cents 7.0);
const OSC_2: [PatchParamDesc; 9] = osc_rows!(2, wave 3.0, level 0.3, semis -12.0, cents 0.0);

/// A routing amount in octaves.
const fn oct(id: PatchParamId, name: &'static str, default: f32) -> PatchParamDesc {
    PatchParamDesc::new(id, Section::Mod, name, ParamUnit::Octaves)
        .range(Range {
            min: -5.0,
            max: 5.0,
            default,
        })
        .steps(Steps {
            coarse: 0.5,
            fine: 0.05,
        })
}

const GLOBAL_ROWS: [PatchParamDesc; 6] = [
    PatchParamDesc::new(
        PatchParamId(p::VOICES),
        Section::Global,
        "Voices",
        ParamUnit::None,
    )
    .stepped()
    .range(Range {
        min: 1.0,
        max: 16.0,
        default: 16.0,
    }),
    toggle(PatchParamId(p::LEGATO), Section::Global, "Legato"),
    PatchParamDesc::new(
        PatchParamId(p::GLIDE_S),
        Section::Global,
        "Glide",
        ParamUnit::StoredMs,
    )
    .range(Range {
        min: 0.0,
        max: 10_000.0,
        default: 0.0,
    }),
    PatchParamDesc::new(
        PatchParamId(p::VEL_SENS),
        Section::Global,
        "Velocity sens",
        ParamUnit::None,
    )
    .range(Range {
        min: 0.0,
        max: 1.0,
        default: 0.6,
    }),
    PatchParamDesc::new(
        PatchParamId(p::PAN),
        Section::Global,
        "Pan",
        ParamUnit::None,
    )
    .range(Range {
        min: -1.0,
        max: 1.0,
        default: 0.0,
    }),
    PatchParamDesc::new(
        PatchParamId(p::TRIM_DB),
        Section::Global,
        "Trim",
        ParamUnit::Db,
    )
    .range(Range {
        min: -60.0,
        max: 12.0,
        default: -3.0,
    })
    .steps(Steps {
        coarse: 3.0,
        fine: 0.5,
    }),
];

const FILTER_ROWS: [PatchParamDesc; 5] = [
    choice(
        (PatchParamId(p::FILTER_MODE), Section::Filter, "Mode"),
        FILTER_MODES,
        0.0,
    ),
    PatchParamDesc::new(
        PatchParamId(p::FILTER_CUTOFF_HZ),
        Section::Filter,
        "Cutoff",
        ParamUnit::Hz,
    )
    .log()
    .range(Range {
        min: 20.0,
        max: 20_000.0,
        default: 2000.0,
    }),
    PatchParamDesc::new(
        PatchParamId(p::FILTER_RESONANCE),
        Section::Filter,
        "Resonance",
        ParamUnit::None,
    )
    .range(Range {
        min: 0.0,
        max: 0.98,
        default: 0.2,
    }),
    PatchParamDesc::new(
        PatchParamId(p::FILTER_KEYTRACK),
        Section::Filter,
        "Keytrack",
        ParamUnit::None,
    )
    .range(Range {
        min: 0.0,
        max: 1.0,
        default: 0.5,
    }),
    PatchParamDesc::new(
        PatchParamId(p::FILTER_DRIVE),
        Section::Filter,
        "Drive",
        ParamUnit::None,
    )
    .range(Range {
        min: 0.0,
        max: 1.0,
        default: 0.0,
    }),
];

const fn sustain(id: PatchParamId, name: &'static str, default: f32) -> PatchParamDesc {
    PatchParamDesc::new(id, Section::Env, name, ParamUnit::None).range(Range {
        min: 0.0,
        max: 1.0,
        default,
    })
}

const ENV_ROWS: [PatchParamDesc; 8] = [
    time(
        PatchParamId(p::AMP_ATTACK_S),
        "Amp attack",
        Range {
            min: 0.001,
            max: 30.0,
            default: 0.005,
        },
    ),
    time(
        PatchParamId(p::AMP_DECAY_S),
        "Amp decay",
        Range {
            min: 0.001,
            max: 30.0,
            default: 0.3,
        },
    ),
    sustain(PatchParamId(p::AMP_SUSTAIN), "Amp sustain", 0.6),
    time(
        PatchParamId(p::AMP_RELEASE_S),
        "Amp release",
        Range {
            min: 0.002,
            max: 30.0,
            default: 0.25,
        },
    ),
    time(
        PatchParamId(p::FILTER_ATTACK_S),
        "Filter attack",
        Range {
            min: 0.001,
            max: 30.0,
            default: 0.005,
        },
    ),
    time(
        PatchParamId(p::FILTER_DECAY_S),
        "Filter decay",
        Range {
            min: 0.001,
            max: 30.0,
            default: 0.4,
        },
    ),
    sustain(PatchParamId(p::FILTER_SUSTAIN), "Filter sustain", 0.3),
    time(
        PatchParamId(p::FILTER_RELEASE_S),
        "Filter release",
        Range {
            min: 0.002,
            max: 30.0,
            default: 0.3,
        },
    ),
];

const LFO_ROWS: [PatchParamDesc; 5] = [
    choice(
        (PatchParamId(p::LFO_WAVE), Section::Lfo, "Wave"),
        LFO_WAVES,
        0.0,
    ),
    PatchParamDesc::new(
        PatchParamId(p::LFO_RATE_HZ),
        Section::Lfo,
        "Rate",
        ParamUnit::Hz,
    )
    .log()
    .range(Range {
        min: 0.01,
        max: 50.0,
        default: 5.0,
    }),
    toggle(PatchParamId(p::LFO_RETRIGGER), Section::Lfo, "Retrigger"),
    PatchParamDesc::new(
        PatchParamId(p::LFO_FADE_S),
        Section::Lfo,
        "Fade in",
        ParamUnit::Ms,
    )
    .range(Range {
        min: 0.0,
        max: 10.0,
        default: 0.0,
    }),
    depth::sync(PatchParamId(p::LFO_SYNC), Section::Lfo),
];

const MOD_ROWS: [PatchParamDesc; 6] = [
    oct(PatchParamId(p::FILTER_ENV_OCT), "Env to cutoff", 2.0),
    PatchParamDesc::new(
        PatchParamId(p::LFO_TO_PITCH_SEMIS),
        Section::Mod,
        "LFO to pitch",
        ParamUnit::Semis,
    )
    .range(Range {
        min: -12.0,
        max: 12.0,
        default: 0.0,
    })
    .steps(Steps {
        coarse: 1.0,
        fine: 0.1,
    }),
    oct(PatchParamId(p::LFO_TO_CUTOFF_OCT), "LFO to cutoff", 0.0),
    PatchParamDesc::new(
        PatchParamId(p::LFO_TO_AMP),
        Section::Mod,
        "LFO to amp",
        ParamUnit::None,
    )
    .range(Range {
        min: 0.0,
        max: 1.0,
        default: 0.0,
    }),
    PatchParamDesc::new(
        PatchParamId(p::LFO_TO_PW),
        Section::Mod,
        "LFO to pulse width",
        ParamUnit::None,
    )
    .range(Range {
        min: -0.4,
        max: 0.4,
        default: 0.0,
    }),
    oct(
        PatchParamId(p::VEL_TO_CUTOFF_OCT),
        "Velocity to cutoff",
        1.0,
    ),
];

const NOISE_ROW: PatchParamDesc = PatchParamDesc::new(
    PatchParamId(p::NOISE_LEVEL),
    Section::Osc,
    "Noise",
    ParamUnit::None,
)
.range(Range {
    min: 0.0,
    max: 1.0,
    default: 0.0,
});

const NOISE_ROWS: [PatchParamDesc; 6] = [
    NOISE_ROW,
    percussion::NOISE_DECAY_ROW,
    percussion::NOISE_HOLD_ROW,
    percussion::NOISE_ATTACK_ROW,
    percussion::PITCH_NOISE_ROWS[0],
    percussion::PITCH_NOISE_ROWS[1],
];

/// The row groups before the mod slots, in display order.
const GROUPS: [&[PatchParamDesc]; 15] = [
    &GLOBAL_ROWS,
    &STRING_ROWS,
    &OSC_0,
    &OSC_1,
    &OSC_2,
    &depth::SPREAD_ROWS,
    &NOISE_ROWS,
    &FILTER_ROWS,
    &ENV_ROWS,
    &depth::MOD_ENV_ROWS,
    &percussion::PITCH_ROWS,
    &LFO_ROWS,
    &depth::LFO2_ROWS,
    &MOD_ROWS,
    depth::SLOT_ROWS.as_flattened(),
];

const TABLE_LEN: usize = {
    let (mut len, mut g) = (0, 0);
    while g < GROUPS.len() {
        len += GROUPS[g].len();
        g += 1;
    }
    len
};

/// Concatenates the row groups.
const fn build_table() -> [PatchParamDesc; TABLE_LEN] {
    let mut out = [NOISE_ROW; TABLE_LEN];
    let (mut at, mut g) = (0, 0);
    while g < GROUPS.len() {
        let mut i = 0;
        while i < GROUPS[g].len() {
            out[at] = GROUPS[g][i];
            at += 1;
            i += 1;
        }
        g += 1;
    }
    out
}

static TABLE: [PatchParamDesc; TABLE_LEN] = build_table();

/// Every row, in display order (sections in [`Section`] order).
pub const PATCH_PARAMS: &[PatchParamDesc] = &TABLE;

/// The row of `id`.
#[must_use]
pub fn desc(id: PatchParamId) -> Option<&'static PatchParamDesc> {
    PATCH_PARAMS.iter().find(|d| d.id == id)
}

/// The rows `patch` has: rows of a missing oscillator are hidden.
pub fn rows_for(patch: &PatchSpec) -> impl Iterator<Item = &'static PatchParamDesc> {
    let oscs = patch.oscs.len();
    PATCH_PARAMS
        .iter()
        .filter(move |d| d.osc.is_none_or(|i| usize::from(i) < oscs))
}

/// Whether the parameter `id` acts on a sound of `model`. A cymbal has nothing
/// that most of them could move.
#[must_use]
pub fn acts_on(model: SoundModel, id: PatchParamId) -> bool {
    match model {
        SoundModel::Synth => !id.is_string(),
        SoundModel::String => !id.needs_oscillators(),
        SoundModel::Ride | SoundModel::Crash => [p::VEL_SENS, p::PAN, p::TRIM_DB].contains(&id.0),
    }
}

fn wave_index(w: Wave) -> f32 {
    match w {
        Wave::Sine => 0.0,
        Wave::Triangle => 1.0,
        Wave::Saw => 2.0,
        Wave::Square => 3.0,
    }
}

fn wave_from(v: f32) -> Wave {
    match v as u8 {
        0 => Wave::Sine,
        1 => Wave::Triangle,
        2 => Wave::Saw,
        _ => Wave::Square,
    }
}

fn mode_index(m: FilterMode) -> f32 {
    match m {
        FilterMode::LowPass => 0.0,
        FilterMode::HighPass => 1.0,
        FilterMode::BandPass => 2.0,
        FilterMode::Notch => 3.0,
    }
}

fn mode_from(v: f32) -> FilterMode {
    match v as u8 {
        0 => FilterMode::LowPass,
        1 => FilterMode::HighPass,
        2 => FilterMode::BandPass,
        _ => FilterMode::Notch,
    }
}

fn lfo_index(w: LfoWave) -> f32 {
    match w {
        LfoWave::Sine => 0.0,
        LfoWave::Triangle => 1.0,
        LfoWave::Saw => 2.0,
        LfoWave::Square => 3.0,
        LfoWave::SampleAndHold => 4.0,
    }
}

fn lfo_from(v: f32) -> LfoWave {
    match v as u8 {
        0 => LfoWave::Sine,
        1 => LfoWave::Triangle,
        2 => LfoWave::Saw,
        3 => LfoWave::Square,
        _ => LfoWave::SampleAndHold,
    }
}

fn flag(on: bool) -> f32 {
    f32::from(u8::from(on))
}

/// A reference to every parameter stored as a plain `f32`, shared and
/// mutable (`$get_osc` is the matching `Vec` accessor).
macro_rules! f32_slot {
    ($name:ident, ($get_osc:ident, $amount:ident, $string:ident) $(, $m:tt)?) => {
        fn $name(&$($m)? self, id: u16) -> Option<&$($m)? f32> {
            // Before the fields below are borrowed.
            if PatchParamId(id).mod_slot().is_some() {
                return self.$amount(PatchParamId(id));
            }
            if PatchParamId(id).is_string() {
                return self.$string(PatchParamId(id));
            }
            let (f, a, e) = (&$($m)? self.filter, &$($m)? self.amp_env, &$($m)? self.filter_env);
            let (l, r) = (&$($m)? self.lfo, &$($m)? self.routing);
            let (l2, m) = (&$($m)? self.lfo2, &$($m)? self.mod_env);
            if let Some((i, field)) = p::split_osc(id) {
                let o = self.oscs.$get_osc(usize::from(i))?;
                return match field {
                    p::OSC_LEVEL => Some(&$($m)? o.level),
                    p::OSC_SEMIS => Some(&$($m)? o.semis),
                    p::OSC_CENTS => Some(&$($m)? o.cents),
                    p::OSC_PULSE_WIDTH => Some(&$($m)? o.pulse_width),
                    p::OSC_FIXED_HZ => Some(&$($m)? o.fixed_freq_hz),
                    p::OSC_ENV_DECAY_S => Some(&$($m)? o.level_env.decay_s),
                    p::OSC_UNI_DETUNE => Some(&$($m)? o.unison.detune_cents),
                    _ => None,
                };
            }
            Some(match id {
                p::GLIDE_S => &$($m)? self.glide_ms,
                p::VEL_SENS => &$($m)? self.vel_sens,
                p::PAN => &$($m)? self.pan,
                p::TRIM_DB => &$($m)? self.trim_db,
                p::NOISE_LEVEL => &$($m)? self.noise.level,
                p::NOISE_ENV_DECAY_S => &$($m)? self.noise.level_env.decay_s,
                p::NOISE_ENV_HOLD_S => &$($m)? self.noise.level_env.hold_s,
                p::NOISE_ENV_ATTACK_S => &$($m)? self.noise.level_env.attack_s,
                p::NOISE_FM_DEPTH => &$($m)? self.noise.fm_depth,
                p::NOISE_FM_RATE_HZ => &$($m)? self.noise.fm_rate_hz,
                p::PITCH_ENV_SEMIS => &$($m)? self.pitch_env.amount_semis,
                p::PITCH_ENV_DECAY_S => &$($m)? self.pitch_env.decay_s,
                p::FILTER_CUTOFF_HZ => &$($m)? f.cutoff_hz,
                p::FILTER_RESONANCE => &$($m)? f.resonance,
                p::FILTER_KEYTRACK => &$($m)? f.keytrack,
                p::FILTER_DRIVE => &$($m)? f.drive,
                p::AMP_ATTACK_S => &$($m)? a.attack_s,
                p::AMP_DECAY_S => &$($m)? a.decay_s,
                p::AMP_SUSTAIN => &$($m)? a.sustain,
                p::AMP_RELEASE_S => &$($m)? a.release_s,
                p::FILTER_ATTACK_S => &$($m)? e.attack_s,
                p::FILTER_DECAY_S => &$($m)? e.decay_s,
                p::FILTER_SUSTAIN => &$($m)? e.sustain,
                p::FILTER_RELEASE_S => &$($m)? e.release_s,
                p::LFO_RATE_HZ => &$($m)? l.rate_hz,
                p::LFO_FADE_S => &$($m)? l.fade_s,
                p::FILTER_ENV_OCT => &$($m)? r.filter_env_oct,
                p::LFO_TO_PITCH_SEMIS => &$($m)? r.lfo_to_pitch_semis,
                p::LFO_TO_CUTOFF_OCT => &$($m)? r.lfo_to_cutoff_oct,
                p::LFO_TO_AMP => &$($m)? r.lfo_to_amp,
                p::LFO_TO_PW => &$($m)? r.lfo_to_pw,
                p::VEL_TO_CUTOFF_OCT => &$($m)? r.vel_to_cutoff_oct,
                p::UNISON_SPREAD => &$($m)? self.unison_spread,
                p::MOD_ATTACK_S => &$($m)? m.attack_s,
                p::MOD_DECAY_S => &$($m)? m.decay_s,
                p::MOD_SUSTAIN => &$($m)? m.sustain,
                p::MOD_RELEASE_S => &$($m)? m.release_s,
                p::LFO2_RATE_HZ => &$($m)? l2.rate_hz,
                p::LFO2_FADE_S => &$($m)? l2.fade_s,
                _ => return None,
            })
        }
    };
}

impl PatchSpec {
    f32_slot!(f32_ref, (get, amount_ref, string_ref));
    f32_slot!(f32_mut, (get_mut, amount_mut, string_mut), mut);

    /// The value of parameter `id`, in `ids::synth` units. `None` for an
    /// unknown id or an oscillator the patch does not have.
    #[must_use]
    pub fn get_param(&self, id: PatchParamId) -> Option<f32> {
        self.f32_ref(id.0)
            .copied()
            .or_else(|| self.index_param(id.0))
    }

    /// The parameters that are whole numbers in the model: counts, flags and
    /// enums.
    fn index_param(&self, id: u16) -> Option<f32> {
        if let Some((i, p::OSC_WAVE)) = p::split_osc(id) {
            return self.oscs.get(usize::from(i)).map(|o| wave_index(o.wave));
        }
        match id {
            p::VOICES => Some(f32::from(self.voices)),
            p::LEGATO => Some(flag(self.legato)),
            p::FILTER_MODE => Some(mode_index(self.filter.mode)),
            p::LFO_WAVE => Some(lfo_index(self.lfo.wave)),
            p::LFO_RETRIGGER => Some(flag(self.lfo.retrigger)),
            _ => self.depth_index(PatchParamId(id)),
        }
    }

    /// Stores `value` clamped by the row (NaN takes the default). Returns
    /// false, changing nothing, for an unknown id or a missing oscillator.
    pub fn set_param(&mut self, id: PatchParamId, value: f32) -> bool {
        let (Some(row), Some(_)) = (desc(id), self.get_param(id)) else {
            return false;
        };
        let v = row.clamp(value);
        if let Some(slot) = self.f32_mut(id.0) {
            *slot = v;
        } else {
            self.store_index(id.0, v);
        }
        true
    }

    /// Clamps every table parameter into its row's range (NaN takes the
    /// default), so a loaded patch holds only values an edit can restore.
    /// In-range values are left untouched, bit for bit.
    pub fn clamp_params(&mut self) {
        for row in PATCH_PARAMS {
            if let Some(v) = self.get_param(row.id)
                && row.clamp(v).to_bits() != v.to_bits()
            {
                self.set_param(row.id, v);
            }
        }
    }

    fn store_index(&mut self, id: u16, v: f32) {
        if let Some((i, p::OSC_WAVE)) = p::split_osc(id) {
            if let Some(o) = self.oscs.get_mut(usize::from(i)) {
                o.wave = wave_from(v);
            }
            return;
        }
        match id {
            p::VOICES => self.voices = v as u8,
            p::LEGATO => self.legato = v != 0.0,
            p::FILTER_MODE => self.filter.mode = mode_from(v),
            p::LFO_WAVE => self.lfo.wave = lfo_from(v),
            p::LFO_RETRIGGER => self.lfo.retrigger = v != 0.0,
            _ => self.store_depth(PatchParamId(id), depth::Clamped(v)),
        }
    }
}

#[cfg(test)]
mod tests;
