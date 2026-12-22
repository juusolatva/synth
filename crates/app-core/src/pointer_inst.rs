//! Instrument pointer gestures (PLAN.md 6.7, M12b S7): a click on a
//! parameter row selects it (section headers are inert), a press or drag on
//! the 8-cell value bar sets the value, and the wheel scrolls the list
//! without moving the selection (`wheel.rs`).
//!
//! The bar is coarse: its first cell is the minimum and its last the maximum.
//! A press on the cell that already holds the stored value changes nothing
//! (a grab), and a drag back to it restores that exact value. The history
//! gesture makes a whole drag one undo step; `h l H L` and typed entry stay
//! the precise ways in.

use crate::app::App;
use crate::drag::DragKind;
use crate::geom_inst::{InstGeom, LAST_BAR_CELL};
use crate::hit::Target;
use crate::hit_inst::hit_inst;
use crate::param_list::{fill, value_at_fill};
use crate::pointer::Pointer;

/// A value-bar drag, frozen at the press.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ParamBarDrag {
    /// The parameter, counted without headers.
    index: usize,
    /// The absolute column of the bar's first cell.
    left: u16,
    /// The bar cell that holds the stored value at the press.
    start_cell: u8,
    /// The stored value at the press.
    start_value: f32,
}

/// The bar cell a stored value lies in, the one a pointer must be on for a
/// grab.
fn cell_of(fill: f32) -> u8 {
    let cell = (fill * f32::from(LAST_BAR_CELL)).round();
    cell.clamp(0.0, f32::from(LAST_BAR_CELL)) as u8
}

impl ParamBarDrag {
    /// The value for the pointer at `col`: the stored one on the grab cell,
    /// else the cell's value. The pointer is clamped to the bar.
    fn value_at(self, col: u16, row: &crate::param_list::ParamRow) -> f32 {
        let cell = col.saturating_sub(self.left).min(u16::from(LAST_BAR_CELL));
        let cell = u8::try_from(cell).unwrap_or(LAST_BAR_CELL);
        if cell == self.start_cell {
            self.start_value
        } else {
            value_at_fill(row, f32::from(cell) / f32::from(LAST_BAR_CELL))
        }
    }
}

impl App {
    /// What the Instrument list shows under the pointer, hit against the view
    /// the screen draws.
    fn inst_target(&self, pointer: Pointer) -> Option<Target> {
        let geom = InstGeom::new(self.ui.viewport.body);
        hit_inst(&geom, &self.instrument_view(), (pointer.col, pointer.row))
    }

    /// A press on the Instrument screen: a row selects, a bar cell selects
    /// and starts the value drag (the left button only; the caller filters).
    pub(crate) fn inst_press(&mut self, pointer: Pointer) -> Option<DragKind> {
        match self.inst_target(pointer)? {
            Target::ParamRow { index } => {
                self.ui.instrument.row = index;
                None
            }
            Target::ParamBar { index, cell } => {
                self.ui.instrument.row = index;
                let sel = self.selected_param()?;
                Some(DragKind::ParamBar(ParamBarDrag {
                    index,
                    left: pointer.col - u16::from(cell),
                    start_cell: cell_of(fill(&sel.row, sel.value)),
                    start_value: sel.value,
                }))
            }
            _ => None,
        }
    }

    pub(crate) fn param_bar_update(&mut self, drag: ParamBarDrag, pointer: Pointer) {
        if self.ui.instrument.row != drag.index {
            return;
        }
        if let Some(sel) = self.selected_param() {
            self.set_param_value(&sel, drag.value_at(pointer.col, &sel.row));
        }
    }
}
