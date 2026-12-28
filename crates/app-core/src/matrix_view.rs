//! What the Mod page shows (PLAN.md 6.4): the table, a sentence about the
//! selected slot, why it is not heard if it is not, and the fixed routings.

use project::ids::synth::{self as ids, MOD_SLOTS, ModField};
use project::patch::{LfoSync, ModDest, ModSlot, ModSource, PatchSpec, SoundModel, Wave};
use project::patch_param::{PatchParamId, acts_on, desc};

use crate::app::App;
use crate::auto_marks::AutoMark;
use crate::matrix_page::mod_cell_desc;
use crate::param_list::{ParamRow, fill, format_value, is_default};
use crate::view::{MatrixView, ModCell, ModSlotView};

/// The name a row's choice or value is shown with, for row `id`.
fn shown(id: u16, value: f32) -> String {
    desc(PatchParamId(id)).map_or_else(String::new, |d| {
        format_value(&ParamRow::from_patch(d), value)
    })
}

/// A source's or destination's name in the table.
fn source_name(source: ModSource) -> String {
    let id = ids::mod_slot(0, ModField::From);
    shown(id, f32::from(source as u8))
}

fn dest_name(to: ModDest) -> String {
    let id = ids::mod_slot(0, ModField::To);
    shown(id, f32::from(to as u8))
}

/// How far `amount` moves `to`, with its unit.
fn reach(to: ModDest, amount: f32) -> String {
    // Adding zero keeps a negative zero from being shown with its sign.
    let moved = amount * to.full_scale() + 0.0;
    match to {
        ModDest::Pitch | ModDest::Osc1Pitch | ModDest::Osc2Pitch | ModDest::Osc3Pitch => {
            format!("{moved:.2} semitones")
        }
        ModDest::Cutoff | ModDest::Lfo1Rate | ModDest::Lfo2Rate => format!("{moved:.2} octaves"),
        _ => format!("{:.1} %", moved * 100.0),
    }
}

/// Said after whatever else: a lane stays on an amount when its slot is cleared.
const AUTOMATED: &str = " The amount is automated.";

/// What slot `number` (from 1) does, or how to make it do something.
fn sentence(number: u8, slot: ModSlot, automated: bool) -> String {
    let unwired = match (slot.from, slot.to) {
        (ModSource::Off, ModDest::Off) => format!(
            "Slot {number} is empty: choose a source under From and a destination under To (enter or left/right)."
        ),
        (_, ModDest::Off) => {
            format!("Slot {number} does nothing until it has a destination under To.")
        }
        (ModSource::Off, _) => {
            format!("Slot {number} does nothing until it has a source under From.")
        }
        (from, to) => return wired_sentence(number, (from, to), slot, automated),
    };
    if automated {
        unwired + AUTOMATED
    } else {
        unwired
    }
}

fn wired_sentence(
    number: u8,
    (from, to): (ModSource, ModDest),
    slot: ModSlot,
    automated: bool,
) -> String {
    let via = match slot.via {
        ModSource::Off => String::new(),
        via => format!(", scaled by {}", source_name(via)),
    };
    let end = if automated {
        format!(".{AUTOMATED}")
    } else if slot.amount == 0.0 {
        ": turn the amount up to hear it.".to_owned()
    } else {
        ".".to_owned()
    };
    format!(
        "Slot {number}: {} moves {} by up to {}{via}{end}",
        source_name(from),
        dest_name(to),
        reach(to, slot.amount),
    )
}

/// The oscillator (from 0) whose pitch or level `to` is, and whether it is
/// the level.
fn oscillator(to: ModDest) -> Option<(usize, bool)> {
    match to {
        ModDest::Osc1Pitch => Some((0, false)),
        ModDest::Osc2Pitch => Some((1, false)),
        ModDest::Osc3Pitch => Some((2, false)),
        ModDest::Osc1Level => Some((0, true)),
        ModDest::Osc2Level => Some((1, true)),
        ModDest::Osc3Level => Some((2, true)),
        _ => None,
    }
}

/// Why a move of `to` is not heard on a string, which has no oscillators.
fn not_on_string(to: ModDest) -> Option<&'static str> {
    match oscillator(to) {
        Some((_, false)) => Some("oscillator pitch does nothing on a string; Pitch does"),
        Some((_, true)) => Some("oscillator level does nothing on a string"),
        None => (to == ModDest::PulseWidth).then_some("pulse width does nothing on a string"),
    }
}

/// Whether on a string `to` alone says whether it is heard. A string always
/// sounds, so its Pitch needs no oscillator.
fn string_decides(to: ModDest) -> bool {
    to == ModDest::Pitch || not_on_string(to).is_some()
}

/// Whether a lane moves the patch row of an id while the song plays.
type Lanes<'a> = &'a dyn Fn(u16) -> bool;

/// Whether `source` goes below zero.
fn bipolar(source: ModSource) -> bool {
    matches!(source, ModSource::Lfo1 | ModSource::Lfo2 | ModSource::Key)
}

/// Whether a lane moves the amount of slot `i` (from 0).
fn amount_lane(lane: Lanes, i: u8) -> bool {
    lane(ids::mod_slot(i, ModField::Amount))
}

/// Whether `slot` is wired up and its amount is not zero for good.
fn moves_something(slot: ModSlot, automated: bool) -> bool {
    let wired = slot.from != ModSource::Off && slot.to != ModDest::Off;
    wired && (automated || slot.amount != 0.0)
}

/// Whether `slot` can ever add to what it moves. A lane may turn its amount up.
fn can_raise(slot: ModSlot, automated: bool) -> bool {
    // A source scaled by itself is squared, so it never goes below zero.
    let swings = slot.from != slot.via && (bipolar(slot.from) || bipolar(slot.via));
    let swings_up = slot.amount < 0.0 && swings;
    slot.from != ModSource::Off && (automated || slot.amount > 0.0 || swings_up)
}

/// Whether oscillator `k` (from 0) makes a sound: the patch has it, and it has
/// a level, a lane moves the level, or a slot can raise it.
fn sounds(patch: &PatchSpec, lane: Lanes, k: usize) -> bool {
    let Some(osc) = patch.oscs.get(k) else {
        return false;
    };
    let raised =
        patch.mods.0.iter().zip(0u8..).any(|(s, i)| {
            oscillator(s.to) == Some((k, true)) && can_raise(*s, amount_lane(lane, i))
        });
    let level = |k: u8| lane(ids::osc(k, ids::OSC_LEVEL));
    raised || osc.level > 0.0 || u8::try_from(k).is_ok_and(level)
}

/// Why nothing is heard of a move of oscillator `k`, if so.
fn dead_oscillator(patch: &PatchSpec, lane: Lanes, k: usize, level: bool) -> Option<String> {
    let n = k + 1;
    if k >= patch.oscs.len() {
        return Some(format!("the patch has no oscillator {n}"));
    }
    (!level && !sounds(patch, lane, k))
        .then(|| format!("oscillator {n} has level 0, so its pitch is not heard"))
}

/// Whether a slot takes the value of `lfo` and moves something heard with it.
fn read_by_a_slot(patch: &PatchSpec, lane: Lanes, lfo: ModSource, rate: ModDest) -> bool {
    let string = patch.model == SoundModel::String;
    patch.mods.0.iter().zip(0u8..).any(|(s, i)| {
        let reads = s.from == lfo || s.via == lfo;
        let dead = s.to == rate || string && not_on_string(s.to).is_some();
        reads && !dead && moves_something(*s, amount_lane(lane, i))
    })
}

/// Whether anything takes the value of `lfo`: a slot, or a fixed routing of
/// LFO 1. A slot that only moves the LFO's own rate does not count, nor does
/// one whose amount stays at zero.
fn is_read(patch: &PatchSpec, lane: Lanes, lfo: ModSource, rate: ModDest) -> bool {
    let r = &patch.routing;
    let fixed = [
        (ids::LFO_TO_PITCH_SEMIS, r.lfo_to_pitch_semis),
        (ids::LFO_TO_CUTOFF_OCT, r.lfo_to_cutoff_oct),
        (ids::LFO_TO_AMP, r.lfo_to_amp),
        (ids::LFO_TO_PW, r.lfo_to_pw),
    ];
    let by_slot = read_by_a_slot(patch, lane, lfo, rate);
    let by_fixed = fixed
        .iter()
        .filter(|&&(id, _)| acts_on(patch.model, PatchParamId(id)))
        .any(|&(id, amount)| amount != 0.0 || lane(id));
    by_slot || lfo == ModSource::Lfo1 && by_fixed
}

/// Why a move of the rate of `lfo` (1 or 2) is not heard, if it is not.
fn dead_rate(patch: &PatchSpec, lane: Lanes, lfo: u8) -> Option<String> {
    let (sync, sync_id, source, rate) = match lfo {
        1 => (
            patch.lfo.sync,
            ids::LFO_SYNC,
            ModSource::Lfo1,
            ModDest::Lfo1Rate,
        ),
        _ => (
            patch.lfo2.sync,
            ids::LFO2_SYNC,
            ModSource::Lfo2,
            ModDest::Lfo2Rate,
        ),
    };
    // A lane may turn the sync off.
    if sync != LfoSync::Off && !lane(sync_id) {
        return Some(format!(
            "LFO {lfo} rate has no effect while LFO {lfo} is synced"
        ));
    }
    (!is_read(patch, lane, source, rate))
        .then(|| format!("nothing uses LFO {lfo}, so its rate is not heard"))
}

/// Whether oscillator `k` sounds as a square, or a lane may make it one.
fn sounds_square(patch: &PatchSpec, lane: Lanes, k: usize) -> bool {
    let by_lane = u8::try_from(k).is_ok_and(|k| lane(ids::osc(k, ids::OSC_WAVE)));
    let square = patch.oscs.get(k).is_some_and(|o| o.wave == Wave::Square);
    sounds(patch, lane, k) && (square || by_lane)
}

/// Why the destination of `slot` does nothing, if it does not.
fn no_effect(patch: &PatchSpec, lane: Lanes, slot: ModSlot) -> Option<String> {
    if patch.model == SoundModel::String && string_decides(slot.to) {
        return not_on_string(slot.to).map(str::to_owned);
    }
    if let Some((k, level)) = oscillator(slot.to) {
        return dead_oscillator(patch, lane, k, level);
    }
    let all = 0..patch.oscs.len();
    match slot.to {
        ModDest::Lfo1Rate => dead_rate(patch, lane, 1),
        ModDest::Lfo2Rate => dead_rate(patch, lane, 2),
        ModDest::Pitch if !all.clone().any(|k| sounds(patch, lane, k)) => {
            Some("no oscillator sounds, so the pitch is not heard".to_owned())
        }
        ModDest::PulseWidth if !all.clone().any(|k| sounds_square(patch, lane, k)) => {
            Some("no square oscillator sounds, so the pulse width is not heard".to_owned())
        }
        _ => None,
    }
}

/// The fixed routings of `patch` that are not zero.
fn always_on(patch: &PatchSpec) -> Vec<String> {
    let r = &patch.routing;
    // A string has no pulse width for the LFO to move.
    let pulse_width = acts_on(patch.model, PatchParamId(ids::LFO_TO_PW));
    let lfo_to_pw = if pulse_width { r.lfo_to_pw } else { 0.0 };
    [
        (
            r.filter_env_oct,
            "Filter env moves Cutoff",
            shown(ids::FILTER_ENV_OCT, r.filter_env_oct),
        ),
        (
            r.lfo_to_pitch_semis,
            "LFO 1 moves Pitch",
            shown(ids::LFO_TO_PITCH_SEMIS, r.lfo_to_pitch_semis),
        ),
        (
            r.lfo_to_cutoff_oct,
            "LFO 1 moves Cutoff",
            shown(ids::LFO_TO_CUTOFF_OCT, r.lfo_to_cutoff_oct),
        ),
        (
            r.lfo_to_amp,
            "LFO 1 moves Volume",
            shown(ids::LFO_TO_AMP, r.lfo_to_amp),
        ),
        (
            lfo_to_pw,
            "LFO 1 moves Pulse width",
            shown(ids::LFO_TO_PW, r.lfo_to_pw),
        ),
        (
            r.vel_to_cutoff_oct,
            "Velocity moves Cutoff",
            shown(ids::VEL_TO_CUTOFF_OCT, r.vel_to_cutoff_oct),
        ),
    ]
    .into_iter()
    .filter(|(amount, ..)| *amount != 0.0)
    .map(|(_, what, by)| format!("{what} by {by}"))
    .collect()
}

/// The table's line of slot `slot`.
fn slot_view(patch: &PatchSpec, slot: u8, mark: Option<AutoMark>) -> ModSlotView {
    let cell = |field| {
        let desc = mod_cell_desc(ModCell { slot, field })?;
        let row = ParamRow::from_patch(desc);
        Some((row, patch.get_param(desc.id)?))
    };
    let cells = ModField::ALL.map(cell);
    let text =
        |c: Option<(ParamRow, f32)>| c.map_or_else(String::new, |(r, v)| format_value(&r, v));
    ModSlotView {
        cells: cells.map(text),
        changed: cells.map(|c| c.is_some_and(|(r, v)| !is_default(&r, v))),
        fill: cell(ModField::Amount).map_or(0.0, |(r, v)| fill(&r, v)),
        mark,
    }
}

impl App {
    /// The Mod page of `patch`.
    pub(crate) fn matrix_view(&self, patch: &PatchSpec) -> MatrixView {
        let selected = self.ui.instrument.cell;
        let mark = |slot| self.sound_mark(PatchParamId(ids::mod_slot(slot, ModField::Amount)));
        let slot = patch.mods.0[usize::from(selected.slot)];
        // A lane that is turned off moves nothing.
        let lane = |id| self.sound_mark(PatchParamId(id)) == Some(AutoMark::On);
        let automated = lane(ids::mod_slot(selected.slot, ModField::Amount));
        // A ride has no voices for a slot or a fixed routing to move.
        let ride = patch.model == SoundModel::Ride;
        let reason = if ride {
            Some("Mod slots do nothing on this sound".to_owned())
        } else {
            no_effect(patch, &lane, slot)
        };
        MatrixView {
            slots: (0..MOD_SLOTS)
                .map(|i| slot_view(patch, i, mark(i)))
                .collect(),
            selected,
            sentence: sentence(selected.slot + 1, slot, automated),
            reason,
            always_on: (!ride).then(|| always_on(patch)),
        }
    }
}
