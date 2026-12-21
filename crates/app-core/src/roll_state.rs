//! The piano roll's UI-only state (never saved) and the viewport the
//! frontend reports (PLAN.md 6.4).

use project::timing::Tick;

use crate::grid::DEFAULT_PITCH;
use crate::snap::{DEFAULT_ROLL_ZOOM_INDEX, DEFAULT_SNAP_INDEX, ROLL_ZOOMS_TICKS_PER_COL, SNAPS};

/// Pitch rows and columns assumed until the frontend reports its own.
const DEFAULT_ROLL_ROWS: u8 = 24;
const DEFAULT_ROLL_COLS: u16 = 80;

/// One note of the roll's clipboard, relative to the selection's top-left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipNote {
    pub dt_ticks: Tick,
    pub dpitch: i16,
    pub length_ticks: Tick,
    pub velocity: u8,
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
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            roll_cols: DEFAULT_ROLL_COLS,
            roll_rows: DEFAULT_ROLL_ROWS,
            lane_rows: 0,
            arr_cols: 0,
            arr_tracks: 0,
        }
    }
}

/// The piano roll's cursor, scroll, snap and zoom.
#[derive(Debug, Clone, PartialEq)]
pub struct RollUi {
    /// A multiple of the snap, from the pattern start.
    pub cursor_tick: Tick,
    pub cursor_pitch: u8,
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
    /// Whether the velocity lane has the keys.
    pub lane_focus: bool,
    pub clipboard: Vec<ClipNote>,
}

impl Default for RollUi {
    fn default() -> Self {
        Self {
            cursor_tick: 0,
            cursor_pitch: DEFAULT_PITCH,
            snap_index: DEFAULT_SNAP_INDEX,
            zoom_index: DEFAULT_ROLL_ZOOM_INDEX,
            scroll_tick: 0,
            pitch_top: 127,
            anchor: None,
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

    /// Scrolls so the cursor row is in the middle (used when it jumps).
    pub fn center_pitch(&mut self, rows: u8) {
        self.pitch_top = self.cursor_pitch.saturating_add(rows / 2).min(127);
    }

    /// Scrolls the least that keeps the cursor row visible.
    pub fn ensure_pitch_visible(&mut self, rows: u8) {
        let rows = rows.max(1);
        if self.cursor_pitch > self.pitch_top {
            self.pitch_top = self.cursor_pitch;
        }
        let bottom = self.pitch_top.saturating_sub(rows - 1);
        if self.cursor_pitch < bottom {
            self.pitch_top = self.cursor_pitch.saturating_add(rows - 1).min(127);
        }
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
