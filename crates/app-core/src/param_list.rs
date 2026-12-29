//! The parameter list shared by the Instrument screen and the Mixer insert
//! editor (PLAN.md 6.4): one row type for patch and effect parameters, the
//! stepping, value formatting and typed-entry parsing over it, and the typed
//! entry state (`ui.entry`) with its key handling.
//!
//! Display units are fixed per row, never switched by magnitude: Hz, ms (all
//! times), dB, semitones, cents, octaves, percent (stored as a fraction).

use engine::effects::{ParamDesc, ParamScale as FxScale, ParamUnit as FxUnit};
use project::ids::{ReturnId, StripId};
use project::patch_param::{ParamScale, ParamUnit, PatchParamDesc, log_or_off};

use crate::app::App;
use crate::channel_page::PadRef;
use crate::key::{Key, KeyChord};
use crate::keymap::Mode;
use crate::mixer_inserts::{InsertAt, ParamTarget};
use crate::param_off::{BarFill, Octaves, OffScale, Stored, fine_octaves};

/// Longest typed entry, in characters.
const ENTRY_MAX_CHARS: usize = 24;

/// Which of a row's two step sizes a key uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepSize {
    Coarse,
    Fine,
}

/// The unit a row is shown and typed in. `Cents`, `Semis` and `Toggle` are
/// only used by patch rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnitKind {
    None,
    Hz,
    Db,
    /// Stored in seconds, shown and typed in milliseconds.
    Ms,
    /// Stored, shown and typed in milliseconds.
    StoredMs,
    /// Stored, shown and typed in seconds.
    Seconds,
    Ratio,
    /// Stored as a fraction, shown and typed x100.
    Percent,
    Semis,
    Octaves,
    Cents,
    /// A whole number indexing `ParamRow::choices`.
    Choice,
    Toggle,
}

/// How steps and typed values map onto the range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ScaleKind {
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

/// One parameter row, whatever table it comes from. Values are in stored
/// units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ParamRow {
    pub name: &'static str,
    pub unit: UnitKind,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub scale: ScaleKind,
    /// The step of the coarse keys (octaves for a log row).
    pub coarse: f32,
    /// The step of the fine keys (octaves for a log row).
    pub fine: f32,
    /// The names of a `Choice` row.
    pub choices: &'static [&'static str],
}

impl ParamRow {
    /// The row of a synth patch parameter.
    pub(crate) fn from_patch(d: &PatchParamDesc) -> Self {
        let (unit, choices): (_, &'static [&'static str]) = match d.unit {
            ParamUnit::None => (UnitKind::None, &[]),
            ParamUnit::Hz => (UnitKind::Hz, &[]),
            ParamUnit::Db => (UnitKind::Db, &[]),
            ParamUnit::Ms => (UnitKind::Ms, &[]),
            ParamUnit::StoredMs => (UnitKind::StoredMs, &[]),
            ParamUnit::Semis => (UnitKind::Semis, &[]),
            ParamUnit::Octaves => (UnitKind::Octaves, &[]),
            ParamUnit::Cents => (UnitKind::Cents, &[]),
            ParamUnit::Percent => (UnitKind::Percent, &[]),
            ParamUnit::Choice(names) => (UnitKind::Choice, names),
            ParamUnit::Toggle => (UnitKind::Toggle, &[]),
        };
        let scale = match d.scale {
            ParamScale::Linear => ScaleKind::Linear,
            ParamScale::Log => ScaleKind::Log,
            ParamScale::Stepped => ScaleKind::Stepped,
            ParamScale::LogOrOff { floor, on } => ScaleKind::LogOrOff { floor, on },
        };
        Self {
            name: d.name,
            unit,
            min: d.min,
            max: d.max,
            default: d.default,
            scale,
            coarse: d.coarse,
            fine: d.fine,
            choices,
        }
    }

    /// The row of an insert effect parameter (used by the insert editor). A
    /// log effect step is a factor increment (0.1 is x1.1; the fine step is a
    /// tenth of the coarse one), which becomes octaves here so both tables
    /// share one stepping rule.
    pub(crate) fn from_effect(d: &ParamDesc) -> Self {
        let (unit, choices): (_, &'static [&'static str]) = match d.unit {
            FxUnit::None => (UnitKind::None, &[]),
            FxUnit::Hz => (UnitKind::Hz, &[]),
            FxUnit::Db => (UnitKind::Db, &[]),
            FxUnit::Ms => (UnitKind::StoredMs, &[]),
            FxUnit::S => (UnitKind::Seconds, &[]),
            FxUnit::Ratio => (UnitKind::Ratio, &[]),
            FxUnit::Percent => (UnitKind::Percent, &[]),
            FxUnit::Choice(names) => (UnitKind::Choice, names),
        };
        let coarse = d.coarse_step();
        let (scale, coarse, fine) = match d.scale {
            FxScale::Linear => (ScaleKind::Linear, coarse, coarse / 10.0),
            FxScale::Log => (
                ScaleKind::Log,
                (1.0 + coarse).log2(),
                (1.0 + coarse / 10.0).log2(),
            ),
            FxScale::Stepped => (ScaleKind::Stepped, coarse, coarse),
        };
        Self {
            name: d.name,
            unit,
            min: d.min,
            max: d.max,
            default: d.default,
            scale,
            coarse,
            fine,
            choices,
        }
    }

    /// `value` clamped to the range, rounded for a stepped row; NaN takes the
    /// default.
    pub(crate) fn clamp(&self, value: f32) -> f32 {
        if let ScaleKind::LogOrOff { floor, .. } = self.scale {
            return log_or_off(value, floor..=self.max);
        }
        if value.is_nan() {
            return self.default;
        }
        let v = value.clamp(self.min, self.max);
        if self.scale == ScaleKind::Stepped {
            v.round()
        } else {
            v
        }
    }
}

/// `current` moved one step of `size` up (`dir` = 1.0) or down (-1.0), clamped
/// to the row. A log row steps by a factor `2^step`, a stepped row by 1.
pub(crate) fn stepped_value(row: &ParamRow, current: f32, size: StepSize, dir: f32) -> f32 {
    let step = match size {
        StepSize::Coarse => row.coarse,
        StepSize::Fine => row.fine,
    };
    let next = match row.scale {
        ScaleKind::Linear => current + dir * step,
        ScaleKind::Log => current.max(row.min) * (dir * step).exp2(),
        ScaleKind::Stepped => current + dir,
        ScaleKind::LogOrOff { floor, on } => OffScale {
            floor,
            max: row.max,
        }
        .stepped(Stored(current), Octaves(dir * step), on),
    };
    snapped_to_default(row, Stored(row.clamp(next)))
}

/// `value`, or the row's default exactly when `value` misses it only by the
/// rounding of steps away and back (within 1% of a fine step). Files leave out
/// a field only at its exact default.
fn snapped_to_default(row: &ParamRow, Stored(value): Stored) -> f32 {
    let off = match row.scale {
        ScaleKind::Linear => value - row.default,
        // Log steps are octaves, so the miss is a ratio.
        ScaleKind::Log => value / row.default - 1.0,
        ScaleKind::Stepped | ScaleKind::LogOrOff { .. } => return value,
    };
    if off.abs() <= row.fine * 0.01 {
        row.default
    } else {
        value
    }
}

impl UnitKind {
    /// A stored value in the unit the row is shown and typed in.
    pub(crate) fn to_display(self, stored: f32) -> f32 {
        match self {
            Self::Ms => stored * 1000.0,
            Self::Percent => stored * 100.0,
            _ => stored,
        }
    }

    /// A value typed in the row's unit, in stored units.
    pub(crate) fn to_stored(self, shown: f32) -> f32 {
        match self {
            Self::Ms => shown / 1000.0,
            Self::Percent => shown / 100.0,
            _ => shown,
        }
    }

    /// A number already in display units, with this unit's suffix and
    /// precision. Times show no decimals from 100 ms up, else one. A
    /// frequency has about three significant digits (no decimals from 100,
    /// one from 10, two from 1, three below) so an LFO rate of 0.01 Hz and its
    /// fine steps stay distinct.
    fn shown_text(self, shown: f32) -> String {
        match self {
            Self::Hz => {
                let decimals = match shown.abs() {
                    a if a >= 100.0 => 0,
                    a if a >= 10.0 => 1,
                    a if a >= 1.0 => 2,
                    _ => 3,
                };
                format!("{shown:.decimals$} Hz")
            }
            Self::Ms | Self::StoredMs if shown.abs() >= 100.0 => format!("{shown:.0} ms"),
            Self::Ms | Self::StoredMs => format!("{shown:.1} ms"),
            Self::Seconds => format!("{shown:.2} s"),
            Self::Db => format!("{shown:.1} dB"),
            Self::Ratio => format!("{shown:.1}:1"),
            Self::Percent => format!("{shown:.1} %"),
            Self::Semis => format!("{shown:.1} st"),
            Self::Octaves => format!("{shown:.2} oct"),
            Self::Cents => format!("{shown:.0} ct"),
            Self::None | Self::Choice | Self::Toggle => format!("{shown:.2}"),
        }
    }
}

impl ParamRow {
    /// The name of choice `stored`, clamped into the list.
    fn choice_name(&self, stored: f32) -> &'static str {
        let last = self.choices.len().saturating_sub(1);
        self.choices
            .get((stored.max(0.0) as usize).min(last))
            .copied()
            .unwrap_or("")
    }
}

/// A stored value as the list shows it, with its unit: `1500 Hz`, `12.5 ms`,
/// `Saw`, `On`, `35.0 %`.
pub(crate) fn format_value(row: &ParamRow, stored: f32) -> String {
    let shown = row.unit.to_display(stored);
    if matches!(row.scale, ScaleKind::LogOrOff { .. }) && stored <= 0.0 {
        return "off".to_owned();
    }
    match row.unit {
        UnitKind::Choice => row.choice_name(stored).to_owned(),
        UnitKind::Toggle => if stored >= 0.5 { "On" } else { "Off" }.to_owned(),
        UnitKind::None if row.scale == ScaleKind::Stepped => format!("{shown:.0}"),
        unit => unit.shown_text(shown),
    }
}

/// What the entry prompt says the row takes: its unit, or the range.
fn unit_hint(row: &ParamRow) -> String {
    match row.unit {
        UnitKind::Hz => "Hz".to_owned(),
        UnitKind::Ms | UnitKind::StoredMs => "ms".to_owned(),
        UnitKind::Seconds => "s".to_owned(),
        UnitKind::Db => "dB".to_owned(),
        UnitKind::Ratio => "ratio".to_owned(),
        UnitKind::Percent => "%".to_owned(),
        UnitKind::Semis => "semitones".to_owned(),
        UnitKind::Octaves => "octaves".to_owned(),
        UnitKind::Cents => "cents".to_owned(),
        UnitKind::Choice => format!("0-{} or name", row.choices.len().saturating_sub(1)),
        UnitKind::Toggle => "0/1/on/off".to_owned(),
        UnitKind::None => format!("{}-{}", row.min, row.max),
    }
}

/// The typed-entry prompt of a row called `label`, e.g. `Cutoff (Hz)> `.
pub(crate) fn prompt(label: &str, row: &ParamRow) -> String {
    format!("{label} ({})> ", unit_hint(row))
}

/// Where `stored` lies in the range of `row`, 0..=1 (log rows on a log axis).
pub(crate) fn fill(row: &ParamRow, stored: f32) -> f32 {
    if let ScaleKind::LogOrOff { floor, .. } = row.scale {
        return OffScale {
            floor,
            max: row.max,
        }
        .fill(Stored(stored));
    }
    let span = row.max - row.min;
    let f = if row.scale == ScaleKind::Log && row.min > 0.0 {
        (stored / row.min).ln() / (row.max / row.min).ln()
    } else if span > 0.0 {
        (stored - row.min) / span
    } else {
        0.0
    };
    if f.is_finite() {
        f.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The value a bar cell at `fill` (0..=1) of the range stands for: the
/// range's ends exactly, between them the point on the row's axis (log rows
/// on a log one) rounded to the row's fine step, so a pointer value is one
/// the fine keys can also reach. A stepped row rounds to a whole number, so a
/// choice row picks an index.
pub(crate) fn value_at_fill(row: &ParamRow, fill: f32) -> f32 {
    if fill.is_nan() || fill <= 0.0 {
        return row.min;
    }
    if fill >= 1.0 {
        return row.max;
    }
    let value = match row.scale {
        ScaleKind::Log if row.min > 0.0 => {
            let octaves = (row.max / row.min).log2() * fill;
            row.min * fine_octaves(row, Octaves(octaves)).exp2()
        }
        ScaleKind::LogOrOff { floor, .. } => {
            let octaves = OffScale {
                floor,
                max: row.max,
            }
            .octaves_at(BarFill(fill));
            floor * fine_octaves(row, octaves).exp2()
        }
        ScaleKind::Linear if row.fine > 0.0 => {
            row.min + ((row.max - row.min) * fill / row.fine).round() * row.fine
        }
        _ => row.min + (row.max - row.min) * fill,
    };
    row.clamp(value)
}

pub(crate) fn is_default(row: &ParamRow, stored: f32) -> bool {
    (stored - row.default).abs() <= f32::EPSILON * row.default.abs().max(1.0)
}

/// A typed number in the unit of the prompt, as stored units.
pub(crate) fn parse_number(text: &str) -> Result<f32, String> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("Not a number: {}", text.trim()))
}

/// A typed choice: an index into `names`, a name, or the start of one name
/// only (case ignored).
pub(crate) fn parse_choice(names: &[&str], text: &str) -> Result<f32, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Type a number or a name".to_owned());
    }
    if text.chars().all(|c| c.is_ascii_digit()) {
        return match text.parse::<usize>() {
            Ok(i) if i < names.len() => Ok(i as f32),
            _ => Err(format!(
                "No choice {text} (0 to {})",
                names.len().saturating_sub(1)
            )),
        };
    }
    let lower = text.to_lowercase();
    // `1/4` is a name of its own and also the start of `1/4D`.
    if let Some(i) = names.iter().position(|n| n.to_lowercase() == lower) {
        return Ok(i as f32);
    }
    let starts: Vec<usize> = (0..names.len())
        .filter(|&i| names[i].to_lowercase().starts_with(&lower))
        .collect();
    match starts[..] {
        [i] => Ok(i as f32),
        [] => Err(format!("No choice named {text}")),
        _ => Err(format!("{text} is ambiguous")),
    }
}

/// What a typed entry means for `row`, in stored units.
pub(crate) fn parse_entry(row: &ParamRow, text: &str) -> Result<f32, String> {
    match row.unit {
        UnitKind::Choice => parse_choice(row.choices, text),
        UnitKind::Toggle => parse_choice(&["off", "on"], text),
        _ if matches!(row.scale, ScaleKind::LogOrOff { .. })
            && text.trim().eq_ignore_ascii_case("off") =>
        {
            Ok(0.0)
        }
        unit => parse_number(text).map(|v| unit.to_stored(v)),
    }
}

/// Whether `c` can start or continue a typed value of `row`.
pub(crate) fn entry_accepts(row: &ParamRow, c: char) -> bool {
    match row.unit {
        // Letters and digits, plus whatever the choice names use (`S&H`).
        UnitKind::Choice => {
            c.is_ascii_alphanumeric() || row.choices.iter().any(|name| name.contains(c))
        }
        UnitKind::Toggle => c.is_ascii_alphanumeric(),
        // The letters of `off`.
        _ if matches!(row.scale, ScaleKind::LogOrOff { .. }) && "oOfF".contains(c) => true,
        _ => c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'),
    }
}

/// What a typed entry will set when it is committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryTarget {
    /// The selected parameter of the Instrument screen.
    PatchParam,
    InsertParam {
        strip: StripId,
        index: u8,
        param: u16,
    },
    Fader(StripId),
    /// The pan of a channel.
    Pan(StripId),
    /// The choke group of a drum pad.
    Choke(PadRef),
    SendLevel {
        strip: StripId,
        to: ReturnId,
    },
    /// The value of the automation point in `ui.auto.typing`.
    AutoValue,
}

/// The typed entry in progress; `ui.entry` is `Some` exactly while the mode
/// is `Mode::Text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub target: EntryTarget,
    pub text: String,
}

impl App {
    /// Starts a typed entry for `target`.
    pub(crate) fn entry_start(&mut self, target: EntryTarget) {
        self.ui.entry = Some(Entry {
            target,
            text: String::new(),
        });
        self.ui.mode = Mode::Text;
    }

    /// Ends typed entry without setting anything.
    fn entry_close(&mut self) {
        self.ui.entry = None;
        self.ui.mode = Mode::Normal;
    }

    /// Typed entry: digits and the like edit the text, `enter` sets the value,
    /// `esc` and `ctrl-c` cancel. The keymap is not consulted.
    pub(crate) fn entry_key(&mut self, chord: KeyChord) {
        let mods = chord.mods();
        let plain = !mods.ctrl && !mods.alt;
        match chord.key() {
            Key::Enter => self.entry_commit(),
            Key::Esc => self.entry_close(),
            Key::Char('c') if mods.ctrl => self.entry_close(),
            Key::Backspace => {
                if self.ui.entry.as_mut().and_then(|e| e.text.pop()).is_none() {
                    self.entry_close();
                }
            }
            Key::Char(c) if plain => self.entry_push(c),
            _ => {}
        }
    }

    /// The row the entry in progress types a value of.
    fn entry_row(&self, target: EntryTarget) -> Option<ParamRow> {
        match target {
            EntryTarget::PatchParam => self.selected_param().map(|sel| sel.row),
            EntryTarget::Fader(_) => Some(crate::mixer_edit::FADER_ROW),
            EntryTarget::Pan(_) => Some(crate::channel_page::PAN_ROW),
            EntryTarget::Choke(_) => Some(crate::channel_page::CHOKE_ROW),
            EntryTarget::InsertParam {
                strip,
                index,
                param,
            } => self
                .editor_param(ParamTarget {
                    at: InsertAt { strip, index },
                    param,
                })
                .map(|p| p.row),
            EntryTarget::SendLevel { .. } => Some(crate::mixer_sends::SEND_ROW),
            EntryTarget::AutoValue => self.auto_typing_row(),
        }
    }

    fn entry_push(&mut self, c: char) {
        let Some(target) = self.ui.entry.as_ref().map(|e| e.target) else {
            return;
        };
        let takes = match target {
            EntryTarget::AutoValue => self.auto_typing_takes(c),
            _ => self
                .entry_row(target)
                .is_some_and(|row| entry_accepts(&row, c)),
        };
        if !takes {
            return;
        }
        if let Some(entry) = self.ui.entry.as_mut()
            && entry.text.chars().count() < ENTRY_MAX_CHARS
        {
            entry.text.push(c);
        }
    }

    /// Sets the typed value, or leaves the parameter and says why not.
    fn entry_commit(&mut self) {
        let Some(entry) = self.ui.entry.take() else {
            return;
        };
        self.ui.mode = Mode::Normal;
        match entry.target {
            EntryTarget::PatchParam => self.patch_entry_commit(&entry.text),
            EntryTarget::Fader(strip) => self.fader_entry_commit(strip, &entry.text),
            EntryTarget::Pan(strip) => self.pan_entry_commit(strip, &entry.text),
            EntryTarget::Choke(pad) => self.choke_entry_commit(pad, &entry.text),
            EntryTarget::InsertParam {
                strip,
                index,
                param,
            } => {
                let at = InsertAt { strip, index };
                self.insert_entry_commit(ParamTarget { at, param }, &entry.text);
            }
            EntryTarget::SendLevel { strip, to } => self.send_entry_commit(strip, to, &entry.text),
            EntryTarget::AutoValue => self.auto_entry_commit(&entry.text),
        }
    }
}
