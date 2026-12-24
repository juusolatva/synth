//! The piano roll's UI-only state (never saved) and the viewport the
//! frontend reports (PLAN.md 6.4).

use std::collections::BTreeSet;

use project::ids::NoteId;
use project::timing::{Tick, snap_floor};

use crate::geom::CellRect;
use crate::grid::DEFAULT_PITCH;
use crate::roll_math::zoom_scroll_at;
use crate::row_map::{RowMap, RowWindow};
use crate::snap::{DEFAULT_ROLL_ZOOM_INDEX, DEFAULT_SNAP_INDEX, ROLL_ZOOMS_TICKS_PER_COL, SNAPS};

/// Pitch rows and columns assumed until the frontend reports its own.
const DEFAULT_ROLL_ROWS: u8 = 24;
const DEFAULT_ROLL_COLS: u16 = 80;
/// Arrangement columns and track rows assumed until the frontend reports.
const DEFAULT_ARR_COLS: u16 = 80;
const DEFAULT_ARR_TRACKS: u16 = 8;
/// The list rows of the Instrument screen at the minimum terminal size.
const DEFAULT_INST_ROWS: u16 = 22;
/// As a 100x30 terminal shows.
const DEFAULT_HELP_ROWS: u16 = 26;
const DEFAULT_HELP_COLS: u16 = 90;

/// One note of the roll's clipboard, relative to the selection's top-left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipNote {
    pub dt_ticks: Tick,
    pub dpitch: i16,
    pub length_ticks: Tick,
    pub velocity: u8,
    /// The pitch it was copied from: the drum grid pastes onto this pad.
    pub pitch: u8,
}

/// What the frontend can show, in its own cells. One struct instead of one
/// setter per number (`App::set_viewport`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewport {
    /// Time columns of the piano roll.
    pub roll_cols: u16,
    /// Pitch rows of the piano roll.
    pub roll_rows: u8,
    /// Rows of the velocity lane (0 while there is none).
    pub lane_rows: u8,
    /// Time columns of the arrangement.
    pub arr_cols: u16,
    /// Track rows of the arrangement.
    pub arr_tracks: u16,
    /// What the Mixer screen can show.
    pub mixer: MixerViewport,
    /// Rows of the Instrument screen's parameter list.
    pub inst_rows: u16,
    /// Rows of the help overlay's page.
    pub help_rows: u16,
    /// Cells across the help overlay's page.
    pub help_cols: u16,
    /// The whole terminal, which the picker is centred on. Zero-sized until
    /// the frontend reports it.
    pub area: CellRect,
    /// The screen body in absolute terminal cells (the block of the current
    /// screen, border included), for the pointer's geometry. Zero-sized
    /// until the frontend reports it.
    pub body: CellRect,
    /// The terminal is below the layout's minimum: pointer input is ignored.
    pub too_small: bool,
}

/// What the Mixer screen can show: how many scrolling strips fit beside the
/// pinned master, and the rows of each block of a strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixerViewport {
    /// Scrolling strips (tracks, then returns); the master is extra.
    pub strips: u16,
    /// Scrolling strips while the insert editor takes the right-hand panel.
    pub strips_with_editor: u16,
    /// Rows of the meter block, with its clip cell on top.
    pub meter_rows: u8,
    pub insert_rows: u8,
    pub send_rows: u8,
}

impl MixerViewport {
    /// How many scrolling strips are shown.
    #[must_use]
    pub fn visible_strips(&self, editor_open: bool) -> u16 {
        if editor_open {
            self.strips_with_editor.min(self.strips)
        } else {
            self.strips
        }
    }
}

impl Default for MixerViewport {
    fn default() -> Self {
        Self {
            strips: 8,
            strips_with_editor: 4,
            meter_rows: 12,
            insert_rows: 4,
            send_rows: 2,
        }
    }
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            roll_cols: DEFAULT_ROLL_COLS,
            roll_rows: DEFAULT_ROLL_ROWS,
            lane_rows: 0,
            arr_cols: DEFAULT_ARR_COLS,
            arr_tracks: DEFAULT_ARR_TRACKS,
            mixer: MixerViewport::default(),
            inst_rows: DEFAULT_INST_ROWS,
            help_rows: DEFAULT_HELP_ROWS,
            help_cols: DEFAULT_HELP_COLS,
            area: CellRect::default(),
            body: CellRect::default(),
            too_small: false,
        }
    }
}

/// The piano roll's cursor, scroll, snap and zoom.
#[derive(Debug, Clone, PartialEq)]
pub struct RollUi {
    /// A multiple of the snap from the pattern start, except right after the
    /// velocity lane jumped onto a note that starts off the grid.
    pub cursor_tick: Tick,
    pub cursor_pitch: u8,
    /// The piano roll's cursor pitch, kept while a drum track has the cursor on
    /// a pad.
    pub synth_pitch: Option<u8>,
    /// Index into [`SNAPS`].
    pub snap_index: usize,
    /// Index into [`ROLL_ZOOMS_TICKS_PER_COL`].
    pub zoom_index: usize,
    /// Left edge of the view, a multiple of the ticks per column.
    pub scroll_tick: Tick,
    /// The highest pitch row shown.
    pub pitch_top: u8,
    /// `Some` while a selection is being made.
    pub anchor: Option<(Tick, u8)>,
    /// The notes a selection edit acts on, frozen from the rectangle when an
    /// edit starts so a moved rectangle does not pick up other notes. `None`
    /// while the rectangle is still being drawn.
    pub selected: Option<BTreeSet<NoteId>>,
    /// Whether the velocity lane has the keys.
    pub lane_focus: bool,
    pub clipboard: Vec<ClipNote>,
}

impl Default for RollUi {
    fn default() -> Self {
        Self {
            cursor_tick: 0,
            cursor_pitch: DEFAULT_PITCH,
            synth_pitch: None,
            snap_index: DEFAULT_SNAP_INDEX,
            zoom_index: DEFAULT_ROLL_ZOOM_INDEX,
            scroll_tick: 0,
            pitch_top: 127,
            anchor: None,
            selected: None,
            lane_focus: false,
            clipboard: Vec::new(),
        }
    }
}

impl RollUi {
    /// Grid size of the cursor in ticks.
    #[must_use]
    pub fn snap_ticks(&self) -> Tick {
        SNAPS[self.snap_index.min(SNAPS.len() - 1)].ticks
    }

    /// Horizontal zoom in ticks per column.
    #[must_use]
    pub fn ticks_per_col(&self) -> Tick {
        ROLL_ZOOMS_TICKS_PER_COL[self.zoom_index.min(ROLL_ZOOMS_TICKS_PER_COL.len() - 1)]
    }

    /// Moves to the next finer (`finer`) or coarser snap and re-floors the
    /// cursor and the selection anchor to the new grid. Returns whether the
    /// snap changed (it stops at both ends of [`SNAPS`]).
    pub fn step_snap(&mut self, finer: bool) -> bool {
        let last = SNAPS.len() - 1;
        let index = self.snap_index.min(last);
        let next = if finer {
            (index + 1).min(last)
        } else {
            index.saturating_sub(1)
        };
        let changed = next != self.snap_index;
        self.snap_index = next;
        self.selected = None;
        let grid = self.snap_ticks();
        self.cursor_tick = snap_floor(self.cursor_tick, grid);
        if let Some((tick, _)) = &mut self.anchor {
            *tick = snap_floor(*tick, grid);
        }
        changed
    }

    /// Zooms in (fewer ticks per column) or out and keeps the cursor on the
    /// same column. Returns whether the zoom changed.
    pub fn step_zoom(&mut self, zoom_in: bool) -> bool {
        self.step_zoom_at(zoom_in, self.cursor_tick)
    }

    /// [`Self::step_zoom`] keeping the column of `pivot_tick` in place.
    pub fn step_zoom_at(&mut self, zoom_in: bool, pivot_tick: Tick) -> bool {
        let last = ROLL_ZOOMS_TICKS_PER_COL.len() - 1;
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

    /// Scrolls the pitch rows by `delta` (positive: towards higher pitches),
    /// keeping the top row in `[rows - 1, 127]` so no row falls below pitch 0.
    pub fn scroll_pitch(&mut self, delta: i32, rows: u8) {
        self.scroll_rows_of(chromatic(rows), delta);
    }

    /// Scrolls so the cursor row is in the middle (used when it jumps).
    pub fn center_pitch(&mut self, rows: u8) {
        self.center_row_of(chromatic(rows));
    }

    /// Scrolls the least that keeps the cursor row visible.
    pub fn ensure_pitch_visible(&mut self, rows: u8) {
        self.reveal_row_of(chromatic(rows));
    }

    /// [`Self::scroll_pitch`] over the rows of `window`.
    pub(crate) fn scroll_rows_of(&mut self, window: RowWindow, delta: i32) {
        let RowWindow { map, rows } = window;
        if map.fits(rows) {
            return;
        }
        let top = map.top_index(self.pitch_top, rows);
        let lowest = map.index(map.pitch(usize::from(rows.max(1) - 1)));
        let delta = isize::try_from(delta).unwrap_or(0);
        self.pitch_top = map.pitch(top.saturating_add_signed(delta).max(lowest));
    }

    /// [`Self::center_pitch`] over the rows of `window`.
    pub(crate) fn center_row_of(&mut self, window: RowWindow) {
        let RowWindow { map, rows } = window;
        if !map.fits(rows) {
            let cursor = map.index(self.cursor_pitch);
            self.pitch_top = map.pitch(cursor + usize::from(rows / 2));
        }
    }

    /// [`Self::ensure_pitch_visible`] over the rows of `window`.
    pub(crate) fn reveal_row_of(&mut self, window: RowWindow) {
        let RowWindow { map, rows } = window;
        if map.fits(rows) {
            return;
        }
        let below = usize::from(rows.max(1) - 1);
        let cursor = map.index(self.cursor_pitch);
        let top = map.top_index(self.pitch_top, rows);
        if cursor > top {
            self.pitch_top = map.pitch(cursor);
        } else if cursor < top.saturating_sub(below) {
            self.pitch_top = map.pitch(cursor + below);
        }
    }
}

/// The piano roll's `rows` rows.
fn chromatic(rows: u8) -> RowWindow {
    RowWindow {
        map: RowMap::Chromatic,
        rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centering_puts_the_cursor_in_the_middle_and_clamps_at_the_top() {
        let mut roll = RollUi {
            cursor_pitch: 60,
            ..RollUi::default()
        };
        roll.center_pitch(24);
        assert_eq!(roll.pitch_top, 72);
        roll.cursor_pitch = 127;
        roll.center_pitch(24);
        assert_eq!(roll.pitch_top, 127);
        roll.cursor_pitch = 116;
        roll.center_pitch(24);
        assert_eq!(roll.pitch_top, 127);
    }

    #[test]
    fn defaults_are_the_m7_grid() {
        let roll = RollUi::default();
        assert_eq!((roll.snap_ticks(), roll.ticks_per_col()), (240, 120));
        assert_eq!(Viewport::default().roll_rows, 24);
    }
}
