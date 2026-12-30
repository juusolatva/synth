//! Instrument pointer gestures (PLAN.md 6.7, M12b S7 and M13b): a click on a
//! parameter row selects it (section headers are inert), a press or drag on
//! the 8-cell value bar sets the value, and the wheel scrolls the list
//! without moving the selection (`wheel.rs`). On the Channel page and in its
//! effect editor every click does what a key does. On the Mod page a click
//! selects a cell, a second one on a name opens its picker, and an amount's
//! bar drags as a row's does.
//!
//! The bar is coarse: its first cell is the minimum and its last the maximum.
//! A press on the cell that already holds the stored value changes nothing
//! (a grab), and a drag back to it restores that exact value. A pointer finer
//! than a cell slides the value instead ([`Slide`]). The history gesture makes
//! a whole drag one undo step; `h l H L` and typed entry stay the precise ways
//! in.

use project::ids::synth::ModField;
use project::ids::{PatchId, StripId};

use crate::action::Action;
use crate::app::App;
use crate::channel_page::{ChannelRow, PAN_ROW};
use crate::drag::DragKind;
use crate::geom_inst::{BAR_CELLS, InstGeom, LAST_BAR_CELL};
use crate::hit::{RowPart, Target};
use crate::hit_inst::hit_inst;
use crate::mixer_inserts::ParamTarget;
use crate::mixer_layout::scale_fill;
use crate::mixer_sends::SendRef;
use crate::param_list::{ParamRow, fill, value_at_fill};
use crate::pointer::Pointer;
use crate::pointer_mixer::level_at_fill;
use crate::spot::{Slide, Spot, UNITS};
use crate::view::{InstPage, ModCell};

/// Which patch parameter a bar belongs to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BarOf {
    /// A row of the Sound page, counted without headers.
    Row(usize),
    /// The amount of a slot of the Mod page.
    Amount(u8),
}

impl BarOf {
    /// The Mod page's cell of the amount of `slot`.
    fn amount(slot: u8) -> ModCell {
        ModCell {
            slot,
            field: ModField::Amount,
        }
    }
}

/// A value-bar drag on the Sound or Mod page, frozen at the press.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ParamBarDrag {
    pub of: BarOf,
    bar: Grab,
}

/// What a value-bar drag of the Channel page or its editor sets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Knob {
    /// A pad's level after its effects.
    Level(StripId),
    Pan(StripId),
    Send(SendRef),
    /// A parameter of the edited effect, with the value the insert saved for
    /// it at the press, if it saved one.
    Param {
        target: ParamTarget,
        saved: Option<f32>,
    },
}

/// A value-bar drag on the Channel page or its editor, frozen at the press.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct KnobDrag {
    pub knob: Knob,
    bar: Grab,
}

/// A press on bar cell `cell`.
#[derive(Debug, Clone, Copy)]
struct BarPress {
    pointer: Pointer,
    cell: u8,
}

/// Where a drag took hold of a bar.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Grab {
    /// The absolute column of the bar's first cell.
    left: u16,
    /// The bar cell that holds the stored value at the press.
    start_cell: u8,
    /// The stored value at the press.
    start_value: f32,
    slide: Option<Slide>,
}

/// The bar cell a stored value lies in, the one a pointer must be on for a
/// grab.
fn cell_of(fill: f32) -> u8 {
    let cell = (fill * f32::from(LAST_BAR_CELL)).round();
    cell.clamp(0.0, f32::from(LAST_BAR_CELL)) as u8
}

impl Grab {
    /// `press` on a value of `value` that fills `filled` of its bar.
    fn new(press: BarPress, value: f32, filled: f32) -> Self {
        let left = press.pointer.col.saturating_sub(u16::from(press.cell));
        let start = i64::from(left) * UNITS;
        let line = (start, start + BAR_CELLS as i64 * UNITS);
        let slide = Spot::from(press.pointer).x();
        Self {
            left,
            start_cell: cell_of(filled),
            start_value: value,
            slide: slide.map(|x| Slide::new(line, x, filled)),
        }
    }

    /// `None` with the pointer where it took the stored value (for a pointer
    /// in cells the cell that holds it), else how much of the bar the pointer
    /// stands for. The pointer is clamped to the bar.
    fn moved_to(self, pointer: Pointer) -> Option<f32> {
        if let (Some(slide), Some(x)) = (self.slide, Spot::from(pointer).x()) {
            return slide.fill_at(x);
        }
        let cell = pointer
            .col
            .saturating_sub(self.left)
            .min(u16::from(LAST_BAR_CELL));
        (cell != u16::from(self.start_cell)).then(|| f32::from(cell) / f32::from(LAST_BAR_CELL))
    }

    /// The value of `row` for the pointer.
    fn value_at(self, pointer: Pointer, row: &ParamRow) -> f32 {
        self.moved_to(pointer)
            .map_or(self.start_value, |f| value_at_fill(row, f))
    }

    /// The level for the pointer, on the Mixer's fader scale.
    fn level_at(self, pointer: Pointer) -> f32 {
        self.moved_to(pointer)
            .map_or(self.start_value, level_at_fill)
    }
}

impl App {
    /// What the Instrument screen shows under the pointer, hit against the
    /// view the screen draws.
    fn inst_target(&self, pointer: Pointer) -> Option<Target> {
        let geom = InstGeom::new(self.ui.viewport.body);
        hit_inst(&geom, &self.instrument_view(), (pointer.col, pointer.row))
    }

    /// A press on the Instrument screen (the left button only; the caller
    /// filters): a click acts at once, a bar cell also starts the value drag.
    pub(crate) fn inst_press(&mut self, pointer: Pointer) -> Option<DragKind> {
        match self.inst_target(pointer)? {
            Target::ParamRow { index } => self.ui.instrument.row = index,
            Target::ParamBar { index, cell } => {
                return self.param_bar_press(BarOf::Row(index), BarPress { pointer, cell });
            }
            Target::ModCell { cell } => self.mod_cell_click(cell),
            Target::ModBar { slot, cell } => {
                return self.param_bar_press(BarOf::Amount(slot), BarPress { pointer, cell });
            }
            // The shown page's name does nothing; another is `m` or `f`.
            Target::PageName { page } if page != self.ui.instrument.page => {
                let from_mod = self.ui.instrument.page == InstPage::Mod;
                self.dispatch(match page {
                    InstPage::Mod => Action::InstrumentModPage,
                    InstPage::Sound if from_mod => Action::InstrumentModPage,
                    InstPage::Sound | InstPage::Channel => Action::InstrumentPage,
                });
            }
            Target::PadArrow { next: true } => self.dispatch(Action::CursorOctaveUp),
            Target::PadArrow { next: false } => self.dispatch(Action::CursorOctaveDown),
            // While the editor has the keys the list is inert, as the Mixer
            // is under its editor.
            Target::ChannelRow { row, part } if self.chain_cursor().editor.is_none() => {
                return self.channel_press(row, part, pointer);
            }
            Target::EditorClose => self.dispatch(Action::MixerEditorClose),
            Target::EditorState => self.dispatch(Action::MixerBypass),
            Target::EditorRow { index } => self.editor_select(index),
            Target::EditorBar { index, cell } => {
                self.editor_select(index);
                return self.editor_bar_press(BarPress { pointer, cell });
            }
            _ => {}
        }
        None
    }

    /// A click on a cell selects it; a second one on a name picks from its
    /// list. An amount is set on its bar.
    fn mod_cell_click(&mut self, cell: ModCell) {
        let was_selected = self.ui.instrument.cell == cell;
        self.ui.instrument.cell = cell;
        if was_selected && cell.field != ModField::Amount {
            self.dispatch(Action::ParamEnterValue);
        }
    }

    fn param_bar_press(&mut self, of: BarOf, press: BarPress) -> Option<DragKind> {
        match of {
            BarOf::Row(index) => self.ui.instrument.row = index,
            BarOf::Amount(slot) => self.ui.instrument.cell = BarOf::amount(slot),
        }
        let sel = self.selected_param()?;
        let filled = fill(&sel.row, sel.value);
        Some(DragKind::ParamBar(ParamBarDrag {
            of,
            bar: Grab::new(press, sel.value, filled),
        }))
    }

    pub(crate) fn param_bar_update(&mut self, drag: ParamBarDrag, pointer: Pointer) {
        let cursor_there = match drag.of {
            BarOf::Row(index) => self.ui.instrument.row == index,
            BarOf::Amount(slot) => self.ui.instrument.cell == BarOf::amount(slot),
        };
        if !cursor_there {
            return;
        }
        if let Some(sel) = self.selected_param() {
            self.set_param_value(&sel, drag.bar.value_at(pointer, &sel.row));
        }
    }

    /// A press on a Channel page row selects it and does what its part says.
    fn channel_press(
        &mut self,
        row: ChannelRow,
        part: RowPart,
        pointer: Pointer,
    ) -> Option<DragKind> {
        let patch = self.channel_patch()?;
        let was_selected = self.channel_row(patch) == row;
        self.ui.instrument.channel.row = row;
        match part {
            RowPart::Bar(cell) => {
                return self.channel_bar_press(patch, BarPress { pointer, cell });
            }
            RowPart::Remove => self.dispatch(Action::MixerRemove),
            RowPart::Bypass => self.dispatch(Action::MixerBypass),
            RowPart::Tap => self.dispatch(Action::MixerAlt),
            RowPart::Body => self.channel_row_click(row, was_selected),
        }
        None
    }

    /// A click on a row itself: a `+ add` row opens its picker (with no
    /// return yet, makes one), and a second click on an effect, on mute or on
    /// the choke group opens the editor, toggles or types.
    fn channel_row_click(&mut self, row: ChannelRow, was_selected: bool) {
        let action = match row {
            ChannelRow::AddInsert => Action::ChannelAddEffect,
            ChannelRow::AddSend if self.project.mixer.returns.is_empty() => Action::MixerAddReturn,
            ChannelRow::AddSend => Action::ChannelAddSend,
            ChannelRow::Insert(_) if was_selected => Action::MixerEdit,
            ChannelRow::Mute if was_selected => Action::MixerMute,
            ChannelRow::Choke if was_selected => Action::ParamEnterValue,
            _ => return,
        };
        self.dispatch(action);
    }

    /// The drag of the bar of the selected level, pan or send row.
    fn channel_bar_press(&mut self, patch: PatchId, press: BarPress) -> Option<DragKind> {
        let strip = StripId::Channel(patch);
        let (knob, value) = match self.channel_row(patch) {
            ChannelRow::Level => (Knob::Level(strip), self.strip_fader_db(strip)),
            ChannelRow::Pan => (Knob::Pan(strip), self.channel_pan(strip)),
            ChannelRow::Send(i) => {
                let send = self.strip_sends(strip).get(usize::from(i))?;
                let at = SendRef { strip, to: send.to };
                (Knob::Send(at), send.level_db)
            }
            _ => return None,
        };
        let filled = match knob {
            Knob::Pan(_) => fill(&PAN_ROW, value),
            _ => scale_fill(value),
        };
        let bar = Grab::new(press, value, filled);
        Some(DragKind::Knob(KnobDrag { knob, bar }))
    }

    /// Selects parameter `index` of the effect editor.
    fn editor_select(&mut self, index: usize) {
        if let Some(editor) = self.chain_editor_mut() {
            editor.row = index;
        }
    }

    /// The drag of the bar of the editor's selected parameter.
    fn editor_bar_press(&mut self, press: BarPress) -> Option<DragKind> {
        let target = ParamTarget::from(self.chain_cursor().editor?);
        let p = self.editor_param(target)?;
        let knob = Knob::Param {
            target,
            saved: p.stored.then_some(p.value),
        };
        let filled = fill(&p.row, p.value);
        let bar = Grab::new(press, p.value, filled);
        Some(DragKind::Knob(KnobDrag { knob, bar }))
    }

    pub(crate) fn knob_update(&mut self, drag: KnobDrag, pointer: Pointer) {
        let bar = drag.bar;
        match drag.knob {
            Knob::Level(strip) => self.mixer_set_fader_db(strip, bar.level_at(pointer), false),
            Knob::Pan(strip) => match bar.moved_to(pointer) {
                // The stored value goes back as it was, unrounded.
                None => self.mixer_put_pan(strip, bar.start_value, false),
                Some(f) => self.mixer_set_pan(strip, value_at_fill(&PAN_ROW, f), false),
            },
            Knob::Send(at) => match bar.moved_to(pointer) {
                None => self.mixer_put_send_level(at, bar.start_value, false),
                Some(f) => self.mixer_set_send_level(at, level_at_fill(f), false),
            },
            Knob::Param { target, saved } => {
                self.param_knob_update(target, bar.moved_to(pointer), saved);
            }
        }
    }

    /// An editor parameter's bar, at `moved` of it or back on the grab cell,
    /// where a parameter that had no saved value loses its key again.
    fn param_knob_update(&mut self, target: ParamTarget, moved: Option<f32>, saved: Option<f32>) {
        let Some(row) = self.editor_param(target).map(|p| p.row) else {
            return;
        };
        let value = moved.map(|f| value_at_fill(&row, f)).or(saved);
        self.set_insert_param(target, value, false);
    }
}
