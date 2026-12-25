//! The rows of unison, pink noise, LFO sync, LFO 2, the mod envelope and the
//! mod slots (PLAN.md 3.7), and the fields they are stored in as whole
//! numbers.

use super::{
    LFO_WAVES, ParamUnit, PatchParamDesc, PatchParamId, Range, Section, Steps, choice, flag,
    lfo_from, lfo_index, sustain, time, toggle,
};
use crate::ids::synth as p;
use crate::note_len::NOTE_LENGTHS;
use crate::patch::{
    DEFAULT_UNISON_SPREAD, LfoSync, ModDest, ModSlot, ModSource, NoiseKind, PatchSpec,
};

/// A value its row has already clamped.
#[derive(Clone, Copy)]
pub(super) struct Clamped(pub(super) f32);

/// A parameter id that is being stored.
struct Field(u16);

/// Stores what a slot connects; its amount is a plain `f32` field.
fn store_wiring(slot: &mut ModSlot, field: p::ModField, v: Clamped) {
    match field {
        p::ModField::From => slot.from = variant(&ModSource::ALL, v),
        p::ModField::To => slot.to = variant(&ModDest::ALL, v),
        p::ModField::Via => slot.via = variant(&ModSource::ALL, v),
        p::ModField::Amount => {}
    }
}

const NOISE_COLOURS: &[&str] = &["White", "Pink"];
/// `Off`, then the note lengths.
const SYNC_NAMES: &[&str] = &{
    let mut names = ["Off"; NOTE_LENGTHS.len() + 1];
    let mut i = 0;
    while i < NOTE_LENGTHS.len() {
        names[i + 1] = NOTE_LENGTHS[i].0;
        i += 1;
    }
    names
};
/// The names of [`ModSource::ALL`].
const SOURCE_NAMES: &[&str] = &[
    "-",
    "LFO 1",
    "LFO 2",
    "Amp env",
    "Filter env",
    "Mod env",
    "Velocity",
    "Key",
];
/// The names of [`ModDest::ALL`].
const DEST_NAMES: &[&str] = &[
    "-",
    "Pitch",
    "Osc 1 pitch",
    "Osc 2 pitch",
    "Osc 3 pitch",
    "Cutoff",
    "Resonance",
    "Pulse width",
    "Osc 1 level",
    "Osc 2 level",
    "Osc 3 level",
    "Noise level",
    "Volume",
    "Pan",
    "LFO 1 rate",
    "LFO 2 rate",
];

pub(super) const fn unison(id: PatchParamId) -> PatchParamDesc {
    PatchParamDesc::new(id, Section::Osc, "Unison", ParamUnit::None)
        .stepped()
        .range(Range {
            min: 1.0,
            max: 8.0,
            default: 1.0,
        })
}

pub(super) const fn uni_detune(id: PatchParamId) -> PatchParamDesc {
    PatchParamDesc::new(id, Section::Osc, "Uni detune", ParamUnit::Cents)
        .range(Range {
            min: 0.0,
            max: 100.0,
            default: 15.0,
        })
        .steps(Steps {
            coarse: 5.0,
            fine: 1.0,
        })
}

/// The patch-wide rows that stand before the noise.
pub(super) const SPREAD_ROWS: [PatchParamDesc; 2] = [
    PatchParamDesc::new(
        PatchParamId(p::UNISON_SPREAD),
        Section::Osc,
        "Uni spread",
        ParamUnit::None,
    )
    .range(Range {
        min: 0.0,
        max: 1.0,
        default: DEFAULT_UNISON_SPREAD,
    })
    .steps(Steps {
        coarse: 0.1,
        fine: 0.01,
    }),
    choice(
        (PatchParamId(p::NOISE_KIND), Section::Osc, "Noise colour"),
        NOISE_COLOURS,
        0.0,
    ),
];

pub(super) const MOD_ENV_ROWS: [PatchParamDesc; 4] = [
    time(
        PatchParamId(p::MOD_ATTACK_S),
        "Mod attack",
        Range {
            min: 0.001,
            max: 30.0,
            default: 0.005,
        },
    ),
    time(
        PatchParamId(p::MOD_DECAY_S),
        "Mod decay",
        Range {
            min: 0.001,
            max: 30.0,
            default: 0.3,
        },
    ),
    sustain(PatchParamId(p::MOD_SUSTAIN), "Mod sustain", 0.6),
    time(
        PatchParamId(p::MOD_RELEASE_S),
        "Mod release",
        Range {
            min: 0.002,
            max: 30.0,
            default: 0.25,
        },
    ),
];

pub(super) const fn sync(id: PatchParamId, section: Section) -> PatchParamDesc {
    choice((id, section, "Sync"), SYNC_NAMES, 0.0)
}

pub(super) const LFO2_ROWS: [PatchParamDesc; 5] = [
    choice(
        (PatchParamId(p::LFO2_WAVE), Section::Lfo2, "Wave"),
        LFO_WAVES,
        0.0,
    ),
    PatchParamDesc::new(
        PatchParamId(p::LFO2_RATE_HZ),
        Section::Lfo2,
        "Rate",
        ParamUnit::Hz,
    )
    .log()
    .range(Range {
        min: 0.01,
        max: 50.0,
        default: 5.0,
    }),
    toggle(PatchParamId(p::LFO2_RETRIGGER), Section::Lfo2, "Retrigger"),
    PatchParamDesc::new(
        PatchParamId(p::LFO2_FADE_S),
        Section::Lfo2,
        "Fade in",
        ParamUnit::Ms,
    )
    .range(Range {
        min: 0.0,
        max: 10.0,
        default: 0.0,
    }),
    sync(PatchParamId(p::LFO2_SYNC), Section::Lfo2),
];

/// The id, section and name of one row of a mod slot.
macro_rules! slot_key {
    ($slot:literal, $field:ident, $name:expr) => {
        (
            PatchParamId(p::mod_slot($slot, p::ModField::$field)),
            Section::Matrix,
            $name,
        )
    };
}

/// The amount row of a mod slot.
macro_rules! amount_row {
    ($slot:literal, $name:expr) => {{
        let (id, section, name) = slot_key!($slot, Amount, $name);
        PatchParamDesc::new(id, section, name, ParamUnit::Percent)
            .range(Range {
                min: -1.0,
                max: 1.0,
                default: 0.0,
            })
            .steps(Steps {
                coarse: 0.05,
                fine: 0.005,
            })
    }};
}

/// The four rows of mod slot `$slot`, shown as number `$n`.
macro_rules! slot_rows {
    ($slot:literal, $n:literal) => {
        [
            choice(
                slot_key!($slot, From, concat!("Mod ", $n, " from")),
                SOURCE_NAMES,
                0.0,
            ),
            choice(
                slot_key!($slot, To, concat!("Mod ", $n, " to")),
                DEST_NAMES,
                0.0,
            ),
            amount_row!($slot, concat!("Mod ", $n, " amount")),
            choice(
                slot_key!($slot, Via, concat!("Mod ", $n, " via")),
                SOURCE_NAMES,
                0.0,
            ),
        ]
    };
}

pub(super) const SLOT_ROWS: [[PatchParamDesc; 4]; p::MOD_SLOTS as usize] = [
    slot_rows!(0, "1"),
    slot_rows!(1, "2"),
    slot_rows!(2, "3"),
    slot_rows!(3, "4"),
    slot_rows!(4, "5"),
    slot_rows!(5, "6"),
    slot_rows!(6, "7"),
    slot_rows!(7, "8"),
];

/// The variant `v` names, the last one past the end.
fn variant<T: Copy>(all: &[T], v: Clamped) -> T {
    all[(v.0 as usize).min(all.len() - 1)]
}

impl PatchSpec {
    /// The value of a count, flag or enum among these rows.
    pub(super) fn depth_index(&self, id: PatchParamId) -> Option<f32> {
        if let Some((i, p::OSC_UNISON)) = p::split_osc(id.0) {
            let osc = self.oscs.get(usize::from(i));
            return osc.map(|o| f32::from(o.unison.voices));
        }
        if let Some((i, field)) = id.mod_slot() {
            let slot = self.mods.0[usize::from(i)];
            return match field {
                p::ModField::From => Some(f32::from(slot.from as u8)),
                p::ModField::To => Some(f32::from(slot.to as u8)),
                p::ModField::Via => Some(f32::from(slot.via as u8)),
                p::ModField::Amount => None,
            };
        }
        match id.0 {
            p::NOISE_KIND => Some(flag(self.noise.kind == NoiseKind::Pink)),
            p::LFO_SYNC => Some(f32::from(self.lfo.sync as u8)),
            p::LFO2_SYNC => Some(f32::from(self.lfo2.sync as u8)),
            p::LFO2_WAVE => Some(lfo_index(self.lfo2.wave)),
            p::LFO2_RETRIGGER => Some(flag(self.lfo2.retrigger)),
            _ => None,
        }
    }

    /// Stores a value of [`PatchSpec::depth_index`].
    pub(super) fn store_depth(&mut self, id: PatchParamId, v: Clamped) {
        if let Some((i, p::OSC_UNISON)) = p::split_osc(id.0) {
            self.store_unison(usize::from(i), v);
        } else if let Some((i, field)) = id.mod_slot() {
            store_wiring(&mut self.mods.0[usize::from(i)], field, v);
        } else {
            self.store_setting(Field(id.0), v);
        }
    }

    fn store_unison(&mut self, osc: usize, v: Clamped) {
        if let Some(o) = self.oscs.get_mut(osc) {
            o.unison.voices = v.0 as u8;
        }
    }

    fn store_setting(&mut self, Field(id): Field, v: Clamped) {
        let on = v.0 != 0.0;
        match id {
            p::NOISE_KIND if on => self.noise.kind = NoiseKind::Pink,
            p::NOISE_KIND => self.noise.kind = NoiseKind::White,
            p::LFO_SYNC => self.lfo.sync = variant(&LfoSync::ALL, v),
            p::LFO2_SYNC => self.lfo2.sync = variant(&LfoSync::ALL, v),
            p::LFO2_WAVE => self.lfo2.wave = lfo_from(v.0),
            p::LFO2_RETRIGGER => self.lfo2.retrigger = on,
            _ => {}
        }
    }

    /// The mod amount `id` names, for [`PatchSpec::get_param`].
    pub(super) fn amount_ref(&self, id: PatchParamId) -> Option<&f32> {
        match id.mod_slot()? {
            (i, p::ModField::Amount) => Some(&self.mods.0[usize::from(i)].amount),
            _ => None,
        }
    }

    pub(super) fn amount_mut(&mut self, id: PatchParamId) -> Option<&mut f32> {
        match id.mod_slot()? {
            (i, p::ModField::Amount) => Some(&mut self.mods.0[usize::from(i)].amount),
            _ => None,
        }
    }
}

impl PatchParamId {
    /// The inverse of [`p::mod_slot`]: `(slot, field)` if this is one.
    #[must_use]
    pub fn mod_slot(self) -> Option<(u8, p::ModField)> {
        let rel = self.0.checked_sub(p::MOD_SLOT_BASE)?;
        let fields = p::ModField::ALL.len();
        let (slot, field) = (usize::from(rel) / fields, usize::from(rel) % fields);
        let slot = u8::try_from(slot).ok().filter(|&s| s < p::MOD_SLOTS)?;
        Some((slot, p::ModField::ALL[field]))
    }

    /// Whether a build before file version 5 does not know the parameter, so
    /// that a lane on it makes a project that version.
    #[must_use]
    pub fn is_depth(self) -> bool {
        if let Some((_, field)) = p::split_osc(self.0) {
            return matches!(field, p::OSC_UNISON | p::OSC_UNI_DETUNE);
        }
        matches!(
            self.0,
            p::NOISE_KIND
                | p::MOD_ATTACK_S..=p::MOD_RELEASE_S
                | p::LFO_SYNC
                | p::UNISON_SPREAD
                | p::LFO2_WAVE..=p::LFO2_SYNC
        ) || self.mod_slot().is_some()
    }
}
