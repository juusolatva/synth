//! Mixer pointer gestures (PLAN.md 6.7, M12b S3): select a strip by its
//! name, drag a fader or the pan, scroll the strip window with the wheel.
//!
//! Every target is absolute: computed from the press (the cell of the
//! column's first row, the stored value) and the pointer, never accumulated.
//! The value at the press row or cell is the stored one, so a press on the
//! cap changes nothing and a drag back to it restores the exact value. A
//! pointer finer than a cell slides the value instead ([`Slide`]). The gesture
//! scope of the history makes the whole drag one undo step.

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
use crate::pointer::Pointer;
use crate::spot::{Slide, Spot, UNITS};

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
    slide: Option<Slide>,
}

/// A pan drag, frozen at the press.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PanDrag {
    pub strip: StripId,
    /// The absolute column of the pan row's first (left) cell.
    pub left: u16,
    /// The stored pan at the press.
    pub start_pan: f32,
    slide: Option<Slide>,
}

/// A level at `fill` of the fader scale: the scale's ends exactly, between them
/// rounded like the keys.
pub(crate) fn level_at_fill(fill: f32) -> f32 {
    let db = SCALE_MIN_DB + fill * (SCALE_MAX_DB - SCALE_MIN_DB);
    rounded(db, DB_SCALE).clamp(SCALE_MIN_DB, SCALE_MAX_DB)
}

impl FaderDrag {
    fn level_at(self, pointer: Pointer) -> f32 {
        match (self.slide, Spot::from(pointer).y()) {
            (Some(slide), Some(y)) => slide.fill_at(y).map_or(self.start_db, level_at_fill),
            _ => self.level_at_row(pointer.row),
        }
    }

    /// The level for the pointer at `row`: the stored one on the row that
    /// holds its cap, the scale's ends on the top and bottom rows, else the
    /// centre of the row's bucket, rounded like the keys.
    fn level_at_row(self, row: u16) -> f32 {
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
    fn pan_at(self, pointer: Pointer) -> f32 {
        match (self.slide, Spot::from(pointer).x()) {
            (Some(slide), Some(x)) => {
                let pan = slide.fill_at(x).map(|fill| fill * 2.0 - 1.0);
                pan.unwrap_or(self.start_pan)
            }
            _ => self.pan_at_col(pointer.col),
        }
    }

    /// The pan for the pointer at `col`: the stored one on the thumb's cell,
    /// else the cell's value (steps of 0.2).
    fn pan_at_col(self, col: u16) -> f32 {
        let cell = u8::try_from(col.saturating_sub(self.left)).unwrap_or(u8::MAX);
        let cell = cell.min(PanThumb::LAST);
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
        match hit_mixer(self.ui.viewport.body, &view, pointer)? {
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
        let (top, rows) = (
            pointer.row - u16::from(row),
            self.mixer_view().layout.fader_rows(),
        );
        let start_db = self.strip_fader_db(strip);
        let up = i64::from(top) * UNITS;
        let line = (up + i64::from(rows) * UNITS, up);
        let slide = Spot::from(pointer).y();
        DragKind::Fader(FaderDrag {
            strip,
            top,
            rows,
            start_db,
            slide: slide.map(|y| Slide::new(line, y, scale_fill(start_db))),
        })
    }

    /// The master has no pan: the press says so, as the keys do.
    fn pan_drag(&mut self, strip: StripId, pointer: Pointer, cell: u8) -> Option<DragKind> {
        let Some(start_pan) = self.strip_model(strip).map(|s| s.pan) else {
            self.set_status(NO_TRIM_PAN);
            return None;
        };
        let left = pointer.col - u16::from(cell);
        // From the middle of the first cell to the middle of the last.
        let start = i64::from(left) * UNITS + UNITS / 2;
        let line = (start, start + i64::from(PanThumb::LAST) * UNITS);
        let fill = (start_pan.clamp(-1.0, 1.0) + 1.0) / 2.0;
        let slide = Spot::from(pointer).x();
        Some(DragKind::Pan(PanDrag {
            strip,
            left,
            start_pan,
            slide: slide.map(|x| Slide::new(line, x, fill)),
        }))
    }

    pub(crate) fn mixer_fader_update(&mut self, drag: FaderDrag, pointer: Pointer) {
        self.mixer_set_fader_db(drag.strip, drag.level_at(pointer), false);
    }

    pub(crate) fn mixer_pan_update(&mut self, drag: PanDrag, pointer: Pointer) {
        let pan = drag.pan_at(pointer);
        // The stored value goes back as it was; others are rounded like keys.
        if pan == drag.start_pan {
            self.mixer_put_pan(drag.strip, pan, false);
        } else {
            self.mixer_set_pan(drag.strip, pan, false);
        }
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
        let scrolling = self.mixer_strip_ids().len().saturating_sub(1);
        let last = scrolling.saturating_sub(shown);
        let first = self.ui.mixer.first.saturating_add_signed(delta);
        self.ui.mixer.first = first.min(last);
        self.ui.view_pinned = true;
    }
}
