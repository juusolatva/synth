//! Mixer pointer gestures (PLAN.md 6.7, M12b S3): select a strip by its
//! name, drag a fader or the pan, scroll the strip window with the wheel.
//!
//! Every target is absolute: computed from the press (the cell of the
//! column's first row, the stored value) and the pointer, never accumulated.
//! The value at the press row or cell is the stored one, so a press on the
//! cap changes nothing and a drag back to it restores the exact value. The
//! gesture scope of the history makes the whole drag one undo step.

use project::ids::StripId;

use crate::app::App;
use crate::drag::DragKind;
use crate::hit::Target;
use crate::hit_mixer::hit_mixer;
use crate::mixer_edit::{DB_SCALE, NO_TRIM_PAN, rounded};
use crate::mixer_layout::{
    MixerHit, SCALE_MAX_DB, SCALE_MIN_DB, fader_cap_row, fader_db_at_row, scale_fill,
};
use crate::mixer_pan::PanThumb;
use crate::mixer_ui::Area;
use crate::pointer::{Pointer, Wheel};
use crate::view::Screen;

/// The last pan cell (the thumb scale is 0..=4).
const LAST_PAN_CELL: u8 = 4;

/// A fader drag, frozen at the press.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FaderDrag {
    pub strip: StripId,
    /// The absolute row of the fader column's first (top) row.
    pub top: u16,
    /// Rows of the fader column.
    pub rows: u8,
    /// The stored level at the press.
    pub start_db: f32,
}

/// A pan drag, frozen at the press.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PanDrag {
    pub strip: StripId,
    /// The absolute column of the pan row's first (left) cell.
    pub left: u16,
    /// The stored pan at the press.
    pub start_pan: f32,
}

impl FaderDrag {
    /// The level for the pointer at `row`: the stored one on the row that
    /// holds its cap, the scale's ends on the top and bottom rows, else the
    /// centre of the row's bucket, rounded like the keys.
    fn level_at(self, row: u16) -> f32 {
        let last = self.rows.saturating_sub(1);
        let at = u8::try_from(row.saturating_sub(self.top)).unwrap_or(u8::MAX);
        let at = at.min(last);
        if at == fader_cap_row(scale_fill(self.start_db), self.rows) {
            return self.start_db;
        }
        match at {
            0 => SCALE_MAX_DB,
            _ if at == last => SCALE_MIN_DB,
            _ => rounded(fader_db_at_row(at, self.rows), DB_SCALE),
        }
    }
}

impl PanDrag {
    /// The pan for the pointer at `col`: the stored one on the thumb's cell,
    /// else the cell's value (steps of 0.5).
    fn pan_at(self, col: u16) -> f32 {
        let cell = u8::try_from(col.saturating_sub(self.left)).unwrap_or(u8::MAX);
        let cell = cell.min(LAST_PAN_CELL);
        if cell == PanThumb::of(self.start_pan).0 {
            self.start_pan
        } else {
            PanThumb(cell).pan()
        }
    }
}

impl App {
    /// What the Mixer shows under the pointer, unless the insert editor is
    /// open (it takes no pointer input yet, so keys and mouse agree on what
    /// is active).
    fn mixer_target(&self, pointer: Pointer) -> Option<(StripId, MixerHit)> {
        if self.ui.mixer.editor.is_some() {
            return None;
        }
        let view = self.mixer_view();
        match hit_mixer(self.ui.viewport.body, &view, (pointer.col, pointer.row))? {
            Target::Mixer { strip, hit } => Some((strip, hit)),
            _ => None,
        }
    }

    /// A left press on the Mixer: a name selects its strip, the fader column
    /// and the pan row select it and start a drag. Other parts do nothing yet.
    pub(crate) fn mixer_press(&mut self, pointer: Pointer) -> Option<DragKind> {
        let (strip, hit) = self.mixer_target(pointer)?;
        match hit {
            MixerHit::Name => self.mixer_select(strip, Area::Level),
            MixerHit::Fader(row) => {
                self.mixer_select(strip, Area::Level);
                return Some(self.fader_drag(strip, pointer, row));
            }
            MixerHit::Pan(cell) => {
                self.mixer_select(strip, Area::Level);
                return self.pan_drag(strip, pointer, cell);
            }
            _ => {}
        }
        None
    }

    fn fader_drag(&self, strip: StripId, pointer: Pointer, row: u8) -> DragKind {
        DragKind::Fader(FaderDrag {
            strip,
            top: pointer.row - u16::from(row),
            rows: self.mixer_view().layout.fader_rows(),
            start_db: self.strip_fader_db(strip),
        })
    }

    /// The master has no pan: the press says so, as the keys do.
    fn pan_drag(&mut self, strip: StripId, pointer: Pointer, cell: u8) -> Option<DragKind> {
        let Some(start_pan) = self.strip_model(strip).map(|s| s.pan) else {
            self.set_status(NO_TRIM_PAN);
            return None;
        };
        Some(DragKind::Pan(PanDrag {
            strip,
            left: pointer.col - u16::from(cell),
            start_pan,
        }))
    }

    pub(crate) fn mixer_fader_update(&mut self, drag: FaderDrag, pointer: Pointer) {
        self.mixer_set_fader_db(drag.strip, drag.level_at(pointer.row), false);
    }

    pub(crate) fn mixer_pan_update(&mut self, drag: PanDrag, pointer: Pointer) {
        let pan = drag.pan_at(pointer.col);
        // The stored value goes back as it was; others are rounded like keys.
        if pan == drag.start_pan {
            self.mixer_put_pan(drag.strip, pan, false);
        } else {
            self.mixer_set_pan(drag.strip, pan, false);
        }
    }

    /// The wheel on the Mixer scrolls the strip window by a strip a notch,
    /// both axes alike, and never edits. Ignored during a drag.
    pub(crate) fn mixer_wheel(&mut self, wheel: Wheel) {
        if self.ui.screen != Screen::Mixer || self.ui.drag.is_some() {
            return;
        }
        let delta = match wheel {
            Wheel::Up | Wheel::Left => -1,
            Wheel::Down | Wheel::Right => 1,
        };
        self.mixer_scroll_strips(delta);
    }

    /// Moves the strip window `delta` strips, within the scrolling strips,
    /// and pins the view until the next key.
    pub(crate) fn mixer_scroll_strips(&mut self, delta: isize) {
        let shown = usize::from(
            self.ui
                .viewport
                .mixer
                .visible_strips(self.ui.mixer.editor.is_some()),
        );
        let scrolling = self.mixer_strip_ids().len() - 1;
        let last = scrolling.saturating_sub(shown);
        let first = self.ui.mixer.first.saturating_add_signed(delta);
        self.ui.mixer.first = first.min(last);
        self.ui.view_pinned = true;
    }
}
