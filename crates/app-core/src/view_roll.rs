//! The piano roll's view model: the visible window of the edited pattern.

use project::timing::Tick;

/// One note of the visible window. `start` and `length` are the note's own
/// (pattern ticks), not clipped to the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RollNote {
    pub start: Tick,
    pub length: Tick,
    pub pitch: u8,
    pub velocity: u8,
    /// The note starts before the window's left edge.
    pub cut_left: bool,
    /// The note ends after the window's right edge.
    pub cut_right: bool,
}

/// The piano roll of the Pattern screen.
#[derive(Debug, Clone, PartialEq)]
pub struct RollView {
    /// `None` when the project has no pattern.
    pub pattern_name: Option<String>,
    pub length: Tick,
    /// Grid size of the cursor, in ticks, and its label (`1/16`).
    pub snap_ticks: Tick,
    pub snap_label: &'static str,
    pub beat_ticks: Tick,
    pub bar_ticks: Tick,
    /// Left edge of the window and its size: `cols` columns of
    /// `ticks_per_col` ticks.
    pub scroll_tick: Tick,
    pub cols: u16,
    pub ticks_per_col: Tick,
    pub cursor_tick: Tick,
    pub cursor_pitch: u8,
    /// Velocity of the note under the cursor.
    pub cursor_velocity: Option<u8>,
    /// The highest pitch the view shows; the view scrolls with the cursor.
    pub pitch_top: u8,
    /// The notes that touch the window, in pattern order.
    pub notes: Vec<RollNote>,
    /// The playhead inside the pattern (when it is inside a clip of it on the
    /// slot-0 track), in ticks from the pattern start.
    pub playhead: Option<Tick>,
}

impl RollView {
    /// Snap cells in the pattern (rounded up, at least 1).
    #[must_use]
    pub fn steps(&self) -> u32 {
        let cells = (self.length.max(1) + self.snap_ticks - 1) / self.snap_ticks.max(1);
        u32::try_from(cells).unwrap_or(u32::MAX)
    }
}
