//! The Instrument screen's input (PLAN.md 6.4): moving over the parameter
//! rows, stepping a value, typing one, and the edits they make.

use project::edit::Edit;
use project::ids::PatchId;
use project::patch_param::{ParamScale, ParamUnit, PatchParamDesc, rows_for};

use crate::action::Action;
use crate::app::{App, AuditionReq};
use crate::instrument_view::{format_value, from_display, prompt, row_label};
use crate::key::{Key, KeyChord};
use crate::keymap::Mode;

/// Longest typed entry, in characters.
const ENTRY_MAX_CHARS: usize = 24;

/// Velocity of the instrument audition.
const AUDITION_VELOCITY: u8 = 100;

/// Which of a row's two step sizes a key uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepSize {
    Coarse,
    Fine,
}

/// The selected parameter of the edited patch.
#[derive(Debug, Clone, Copy)]
struct Selected {
    patch: PatchId,
    row: &'static PatchParamDesc,
    value: f32,
}

/// `current` moved one step of `size` up (`dir` = 1.0) or down (-1.0), clamped
/// to the row. A log row steps by a factor `2^step`, a stepped row by 1.
pub(crate) fn stepped_value(row: &PatchParamDesc, current: f32, size: StepSize, dir: f32) -> f32 {
    let step = match size {
        StepSize::Coarse => row.coarse,
        StepSize::Fine => row.fine,
    };
    let next = match row.scale {
        ParamScale::Linear => current + dir * step,
        ParamScale::Log => current.max(row.min) * (dir * step).exp2(),
        ParamScale::Stepped => current + dir,
    };
    row.clamp(next)
}

/// A typed number in the unit of the prompt, as stored units.
pub(crate) fn parse_number(text: &str) -> Result<f32, String> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("Not a number: {}", text.trim()))
}

/// A typed choice: an index into `names`, or the start of a name (case
/// ignored; it must name one choice).
pub(crate) fn parse_choice(names: &[&str], text: &str) -> Result<f32, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Type a number or a name".to_owned());
    }
    if text.chars().all(|c| c.is_ascii_digit()) {
        return match text.parse::<usize>() {
            Ok(i) if i < names.len() => Ok(i as f32),
            _ => Err(format!("No choice {text} (0 to {})", names.len() - 1)),
        };
    }
    let lower = text.to_lowercase();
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
pub(crate) fn parse_entry(row: &PatchParamDesc, text: &str) -> Result<f32, String> {
    match row.unit {
        ParamUnit::Choice(names) => parse_choice(names, text),
        ParamUnit::Toggle => parse_choice(&["off", "on"], text),
        unit => parse_number(text).map(|v| from_display(unit, v)),
    }
}

/// Whether `c` can start or continue a typed value of `row`.
fn entry_accepts(row: &PatchParamDesc, c: char) -> bool {
    match row.unit {
        // Letters and digits, plus whatever the choice names use (`S&H`).
        ParamUnit::Choice(names) => {
            c.is_ascii_alphanumeric() || names.iter().any(|name| name.contains(c))
        }
        ParamUnit::Toggle => c.is_ascii_alphanumeric(),
        _ => c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'),
    }
}

impl App {
    /// Carries out the actions of the Instrument screen.
    pub(crate) fn dispatch_instrument(&mut self, action: Action) {
        match action {
            Action::ParamNext => self.param_move(1),
            Action::ParamPrev => self.param_move(-1),
            Action::ParamCoarseUp => self.param_step(StepSize::Coarse, 1.0),
            Action::ParamCoarseDown => self.param_step(StepSize::Coarse, -1.0),
            Action::ParamFineUp => self.param_step(StepSize::Fine, 1.0),
            Action::ParamFineDown => self.param_step(StepSize::Fine, -1.0),
            Action::ParamDefault => self.param_default(),
            Action::ParamEnterValue => self.entry_open(),
            Action::InstrumentAudition => self.instrument_audition(),
            _ => {}
        }
    }

    fn selected_param(&self) -> Option<Selected> {
        let patch = self.edited_patch_spec()?;
        let row = rows_for(patch).nth(self.ui.instrument.row)?;
        Some(Selected {
            patch: patch.id,
            row,
            value: patch.get_param(row.id)?,
        })
    }

    fn param_move(&mut self, delta: isize) {
        let rows = self.edited_patch_spec().map_or(0, |p| rows_for(p).count());
        let at = self.ui.instrument.row.saturating_add_signed(delta);
        self.ui.instrument.row = at.min(rows.saturating_sub(1));
    }

    fn param_step(&mut self, size: StepSize, dir: f32) {
        if let Some(sel) = self.selected_param() {
            self.set_param_value(sel, stepped_value(sel.row, sel.value, size, dir));
        }
    }

    fn param_default(&mut self) {
        if let Some(sel) = self.selected_param() {
            self.set_param_value(sel, sel.row.default);
        }
    }

    /// Sets the selected parameter through the undo history. One undo step
    /// while the same knob is turned (see `PatchParamId::coalesce_key`). A
    /// value that clamps to the current one is not an edit.
    fn set_param_value(&mut self, sel: Selected, value: f32) {
        let value = sel.row.clamp(value);
        if value == sel.value {
            return;
        }
        let label = format!("{} {}", row_label(sel.row), format_value(sel.row, value));
        let edit = Edit::SetPatchParam {
            patch: sel.patch,
            id: sel.row.id,
            value,
        };
        self.edit(&label, edit, Some(sel.row.id.coalesce_key(sel.patch)));
    }

    /// `a`: sounds the edited track at the cursor pitch for the gate. A key
    /// repeat extends the note instead of retriggering it.
    fn instrument_audition(&mut self) {
        if self.engine_rate().is_none() {
            self.set_status("No audio");
        } else if self.playing {
            self.set_status("Stop playback to audition; edits are audible while playing");
        } else {
            self.audition(AuditionReq {
                pitch: self.ui.roll.cursor_pitch,
                vel: AUDITION_VELOCITY,
                gate_ms: self.gate_ms,
                retrigger: false,
            });
        }
    }

    fn entry_open(&mut self) {
        if self.selected_param().is_none() {
            self.set_status("The track has no patch");
            return;
        }
        self.ui.instrument.entry = Some(String::new());
        self.ui.mode = Mode::Text;
    }

    /// Ends typed entry without setting anything.
    fn entry_close(&mut self) {
        self.ui.instrument.entry = None;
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
                if self
                    .ui
                    .instrument
                    .entry
                    .as_mut()
                    .and_then(String::pop)
                    .is_none()
                {
                    self.entry_close();
                }
            }
            Key::Char(c) if plain => self.entry_push(c),
            _ => {}
        }
    }

    fn entry_push(&mut self, c: char) {
        let Some(sel) = self.selected_param() else {
            return;
        };
        if !entry_accepts(sel.row, c) {
            return;
        }
        if let Some(text) = self.ui.instrument.entry.as_mut()
            && text.chars().count() < ENTRY_MAX_CHARS
        {
            text.push(c);
        }
    }

    /// Sets the typed value, or leaves the parameter and says why not.
    fn entry_commit(&mut self) {
        let text = self.ui.instrument.entry.take().unwrap_or_default();
        self.ui.mode = Mode::Normal;
        let Some(sel) = self.selected_param() else {
            return;
        };
        match parse_entry(sel.row, &text) {
            Ok(value) => self.set_param_value(sel, value),
            Err(message) => self.set_status(format!(
                "{}: {message}",
                prompt(sel.row).trim_end_matches("> ")
            )),
        }
    }
}
