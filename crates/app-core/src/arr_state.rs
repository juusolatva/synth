//! The arrangement's UI-only state (never saved). Zoom, scroll and the view
//! model arrive with the Arrangement screen; until then this holds what the
//! track and clip commands need: the selected track row and the cursor.

use project::timing::Tick;

use crate::snap::{ARR_SNAPS, DEFAULT_ARR_SNAP_INDEX};

/// The arrangement's cursor and snap.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrUi {
    /// Index into `project.tracks` (display order).
    pub row: usize,
    /// The first visible track.
    pub row_top: usize,
    /// Where `:newpat` places a clip (floored to the snap).
    pub cursor_tick: Tick,
    /// Index into [`ARR_SNAPS`].
    pub snap_index: usize,
}

impl Default for ArrUi {
    fn default() -> Self {
        Self {
            row: 0,
            row_top: 0,
            cursor_tick: 0,
            snap_index: DEFAULT_ARR_SNAP_INDEX,
        }
    }
}

impl ArrUi {
    /// Grid size of the cursor in ticks for `time_signature`.
    #[must_use]
    pub fn snap_ticks(&self, time_signature: (u8, u8)) -> Tick {
        ARR_SNAPS[self.snap_index.min(ARR_SNAPS.len() - 1)].ticks(time_signature)
    }
}
