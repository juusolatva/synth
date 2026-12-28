//! The Instrument screen's input (PLAN.md 6.4): moving over the parameter
//! rows, stepping a value, typing one, and the edits they make.

use project::edit::Edit;
use project::ids::PatchId;
use project::ids::synth::ModField;
use project::patch_param::{PatchParamDesc, PatchParamId};

use crate::action::Action;
use crate::app::{App, AuditionReq};
use crate::geom_inst::scroll_offset;
use crate::instrument_view::{list_shape, prompt, row_label, sound_rows};
use crate::matrix_page::mod_cell_desc;
use crate::param_list::{
    EntryTarget, ParamRow, StepSize, format_value, parse_entry, stepped_value,
};
use crate::view::InstPage;

/// Velocity of the instrument audition.
const AUDITION_VELOCITY: u8 = 100;

/// The selected parameter of the edited patch.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Selected {
    patch: PatchId,
    desc: &'static PatchParamDesc,
    pub(crate) row: ParamRow,
    pub(crate) value: f32,
}

impl Selected {
    /// The id of the parameter.
    pub(crate) fn row_id(&self) -> PatchParamId {
        self.desc.id
    }
}

impl App {
    /// Carries out the actions of the Instrument screen.
    pub(crate) fn dispatch_instrument(&mut self, action: Action) {
        if self.dispatch_channel(action) {
            return;
        }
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
            Action::InstrumentModPage => self.toggle_mod_page(),
            Action::ModColumnPrev => self.mod_column_move(-1),
            Action::ModColumnNext => self.mod_column_move(1),
            Action::ModClear => self.mod_clear(),
            Action::SoundSave => self.sound_save(),
            Action::ChainSave => self.chain_save(),
            Action::ChainOpen => self.chain_picker_open(),
            _ => {}
        }
    }

    pub(crate) fn selected_param(&self) -> Option<Selected> {
        let patch = self.edited_patch_spec()?;
        let desc = self.cursor_desc()?;
        Some(Selected {
            patch: patch.id,
            desc,
            row: ParamRow::from_patch(desc),
            value: patch.get_param(desc.id)?,
        })
    }

    /// The table row of what the cursor is on: the Mod page's cell, else the
    /// Sound list's row.
    pub(crate) fn cursor_desc(&self) -> Option<&'static PatchParamDesc> {
        if self.ui.instrument.page == InstPage::Mod {
            return mod_cell_desc(self.ui.instrument.cell);
        }
        self.edited_rows().nth(self.ui.instrument.row)
    }

    /// Keeps the selected row inside the edited patch's list; called when the
    /// edited track (and so maybe the patch) changed.
    pub(crate) fn clamp_instrument_row(&mut self) {
        if self.edited_patch_spec().is_none() {
            return;
        }
        let rows = self.edited_rows().count();
        let row = &mut self.ui.instrument.row;
        let clamped = (*row).min(rows.saturating_sub(1));
        if clamped != *row {
            // A moved selection scrolls into view the way the keys do (a
            // wheel-scrolled list with a still valid row is left alone).
            *row = clamped;
            self.instrument_reveal();
        }
    }

    fn param_move(&mut self, delta: isize) {
        if self.ui.instrument.page == InstPage::Mod {
            return self.mod_slot_move(delta);
        }
        let rows = self.edited_rows().count();
        let at = self.ui.instrument.row.saturating_add_signed(delta);
        self.ui.instrument.row = at.min(rows.saturating_sub(1));
        self.instrument_reveal();
    }

    /// The list's rows (headers included) and where the selected parameter
    /// is among them; zeros while the track has no patch.
    fn instrument_list_shape(&self) -> (usize, usize) {
        self.edited_patch_spec().map_or((0, 0), |p| {
            let pad = self.edited_kit().is_some();
            list_shape(sound_rows(p, pad), p, self.ui.instrument.row)
        })
    }

    /// Scrolls the list so the selected row is in the middle, as far as the
    /// list allows. What a key that moves the selection and a resize do.
    pub(crate) fn instrument_reveal(&mut self) {
        let (total, at) = self.instrument_list_shape();
        let rows = usize::from(self.ui.viewport.inst_rows);
        self.ui.instrument.first = scroll_offset(total, at, rows);
    }

    /// Keeps the list offset inside the list after the rows changed (another
    /// patch, a smaller list), without moving it otherwise.
    pub(crate) fn instrument_fit_list(&mut self) {
        let (total, _) = self.instrument_list_shape();
        let last = total.saturating_sub(usize::from(self.ui.viewport.inst_rows));
        self.ui.instrument.first = self.ui.instrument.first.min(last);
    }

    /// Wheel and `view.scroll_up/down`: the list moves `delta` rows, the
    /// selection stays.
    pub(crate) fn instrument_scroll(&mut self, delta: isize) {
        // The other pages have no scrolling of their own; the hidden sound
        // list stays put.
        if self.ui.instrument.page != InstPage::Sound {
            return;
        }
        let (total, _) = self.instrument_list_shape();
        let last = total.saturating_sub(usize::from(self.ui.viewport.inst_rows));
        let first = self.ui.instrument.first.saturating_add_signed(delta);
        self.ui.instrument.first = first.min(last);
    }

    fn param_step(&mut self, size: StepSize, dir: f32) {
        if let Some(sel) = self.selected_param() {
            self.set_param_value(&sel, stepped_value(&sel.row, sel.value, size, dir));
        }
    }

    fn param_default(&mut self) {
        if let Some(sel) = self.selected_param() {
            self.set_param_value(&sel, sel.row.default);
        }
    }

    /// Sets the selected parameter through the undo history. One undo step
    /// while the same knob is turned (see `PatchParamId::coalesce_key`). A
    /// value that clamps to the current one is not an edit.
    pub(crate) fn set_param_value(&mut self, sel: &Selected, value: f32) {
        let value = sel.row.clamp(value);
        if value == sel.value {
            return;
        }
        let label = format!("{} {}", row_label(sel.desc), format_value(&sel.row, value));
        let edit = Edit::SetPatchParam {
            patch: sel.patch,
            id: sel.desc.id,
            value,
        };
        self.edit(&label, edit, Some(sel.desc.id.coalesce_key(sel.patch)));
    }

    /// `a`: sounds the edited track at the cursor pitch (on a drum track, the
    /// current pad) for the gate. A key
    /// repeat extends the note instead of retriggering it.
    fn instrument_audition(&mut self) {
        if self.engine_rate().is_none() {
            self.set_error("No audio");
        } else if self.playing {
            self.set_status("Stop playback to audition, or play with ctrl-k; edits are audible");
        } else {
            self.audition(AuditionReq {
                pitch: self.ui.roll.cursor_pitch,
                vel: AUDITION_VELOCITY,
                gate_ms: self.gate_ms,
                retrigger: false,
                live: false,
            });
        }
    }

    fn entry_open(&mut self) {
        let Some(sel) = self.selected_param() else {
            self.set_error("The track has no patch");
            return;
        };
        // A slot's names are picked from a list: some cannot be typed.
        match sel.row_id().mod_slot() {
            Some((_, field)) if field != ModField::Amount => self.mod_picker_open(field, &sel),
            _ => self.entry_start(EntryTarget::PatchParam),
        }
    }

    /// Sets the typed value of the selected parameter, or leaves it and says
    /// why not.
    pub(crate) fn patch_entry_commit(&mut self, text: &str) {
        let Some(sel) = self.selected_param() else {
            return;
        };
        match parse_entry(&sel.row, text) {
            Ok(value) => self.set_param_value(&sel, value),
            Err(message) => self.set_status(format!(
                "{}: {message}",
                prompt(sel.desc).trim_end_matches("> ")
            )),
        }
    }
}
