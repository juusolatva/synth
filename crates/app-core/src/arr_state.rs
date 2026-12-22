//! The arrangement's UI-only state (never saved): the cursor (a track row and
//! a tick), snap, zoom and scroll (PLAN.md 6.4).

use project::timing::{Tick, snap_floor};

use crate::roll_math::{ensure_row_visible, zoom_scroll_at};
use crate::snap::{
    ARR_SNAPS, ARR_ZOOMS_TICKS_PER_COL, ArrSnap, DEFAULT_ARR_SNAP_INDEX, DEFAULT_ARR_ZOOM_INDEX,
};

/// The arrangement's cursor, snap, zoom and scroll.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrUi {
    /// Index into `project.tracks` (display order).
    pub row: usize,
    /// The first visible track.
    pub row_top: usize,
    /// Where clips are placed and operations act (a multiple of the snap).
    pub cursor_tick: Tick,
    /// Index into [`ARR_SNAPS`].
    pub snap_index: usize,
    /// Index into [`ARR_ZOOMS_TICKS_PER_COL`].
    pub zoom_index: usize,
    /// Left edge of the view, a multiple of the ticks per column.
    pub scroll_tick: Tick,
}

impl Default for ArrUi {
    fn default() -> Self {
        Self {
            row: 0,
            row_top: 0,
            cursor_tick: 0,
            snap_index: DEFAULT_ARR_SNAP_INDEX,
            zoom_index: DEFAULT_ARR_ZOOM_INDEX,
            scroll_tick: 0,
        }
    }
}

impl ArrUi {
    /// The current snap.
    #[must_use]
    pub fn snap(&self) -> ArrSnap {
        ARR_SNAPS[self.snap_index.min(ARR_SNAPS.len() - 1)]
    }

    /// Grid size of the cursor in ticks for `time_signature`.
    #[must_use]
    pub fn snap_ticks(&self, time_signature: (u8, u8)) -> Tick {
        self.snap().ticks(time_signature)
    }

    /// Horizontal zoom in ticks per column.
    #[must_use]
    pub fn ticks_per_col(&self) -> Tick {
        ARR_ZOOMS_TICKS_PER_COL[self.zoom_index.min(ARR_ZOOMS_TICKS_PER_COL.len() - 1)]
    }

    /// Moves to the next finer (`finer`) or coarser snap and re-floors the
    /// cursor to the new grid. Returns whether the snap changed.
    pub fn step_snap(&mut self, finer: bool, time_signature: (u8, u8)) -> bool {
        let last = ARR_SNAPS.len() - 1;
        let index = self.snap_index.min(last);
        let next = if finer {
            (index + 1).min(last)
        } else {
            index.saturating_sub(1)
        };
        let changed = next != self.snap_index;
        self.snap_index = next;
        let grid = self.snap_ticks(time_signature);
        self.cursor_tick = snap_floor(self.cursor_tick, grid);
        changed
    }

    /// Zooms in (fewer ticks per column) or out and keeps the cursor on the
    /// same column. Returns whether the zoom changed.
    pub fn step_zoom(&mut self, zoom_in: bool) -> bool {
        self.step_zoom_at(zoom_in, self.cursor_tick)
    }

    /// [`Self::step_zoom`] keeping the column of `pivot_tick` in place.
    pub fn step_zoom_at(&mut self, zoom_in: bool, pivot_tick: Tick) -> bool {
        let last = ARR_ZOOMS_TICKS_PER_COL.len() - 1;
        let index = self.zoom_index.min(last);
        let next = if zoom_in {
            index.saturating_sub(1)
        } else {
            (index + 1).min(last)
        };
        let changed = next != self.zoom_index;
        let old = self.ticks_per_col();
        self.zoom_index = next;
        let new = self.ticks_per_col();
        self.scroll_tick = zoom_scroll_at(pivot_tick, self.scroll_tick, old, new);
        changed
    }

    /// Scrolls the track rows by `delta`, keeping `rows` rows of the
    /// `tracks` tracks in view.
    pub fn scroll_rows(&mut self, delta: isize, rows: usize, tracks: usize) {
        let last = tracks.saturating_sub(rows.max(1));
        self.row_top = self.row_top.saturating_add_signed(delta).min(last);
    }

    /// Scrolls the track rows the least that keeps the cursor row inside
    /// `rows` visible rows.
    pub fn ensure_row_visible(&mut self, rows: usize) {
        self.row_top = ensure_row_visible(self.row_top, self.row, rows);
    }
}
