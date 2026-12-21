//! UI-only state: what is shown and where the cursor is. Never saved.

use project::ids::PatternId;
use project::patch::PatchSpec;

use crate::grid::DEFAULT_PITCH;
use crate::keymap::Mode;
use crate::view::Screen;

/// Visible pitch rows assumed until the frontend reports its own.
pub const DEFAULT_GRID_ROWS: u8 = 24;

/// How long a status message stays, in milliseconds.
pub const STATUS_MS: u64 = 4000;

/// The open patch picker.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Picker {
    /// What can be chosen: "Init", then the factory presets.
    pub items: Vec<PatchSpec>,
    pub selected: usize,
}

/// The Instrument screen's cursor and typed entry.
#[derive(Debug, Default)]
pub(crate) struct InstrumentUi {
    /// The selected parameter, counted over the rows of the edited patch
    /// (section headers are not counted).
    pub row: usize,
    /// The text typed so far; `Some` exactly while the mode is `Mode::Text`.
    pub entry: Option<String>,
}

#[derive(Debug)]
pub(crate) struct UiModel {
    pub screen: Screen,
    pub mode: Mode,
    pub cursor_step: u32,
    pub cursor_pitch: u8,
    /// The highest pitch row shown.
    pub pitch_top: u8,
    pub grid_rows: u8,
    /// The pattern the grid edits.
    pub pattern: Option<PatternId>,
    pub picker: Option<Picker>,
    pub help: bool,
    pub command_line: String,
    pub instrument: InstrumentUi,
    /// Message and the time (ms) it expires.
    pub status: Option<(String, u64)>,
}

impl UiModel {
    pub fn new() -> Self {
        let mut ui = Self {
            screen: Screen::Pattern,
            mode: Mode::Normal,
            cursor_step: 0,
            cursor_pitch: DEFAULT_PITCH,
            pitch_top: 127,
            grid_rows: DEFAULT_GRID_ROWS,
            pattern: None,
            picker: None,
            help: false,
            command_line: String::new(),
            instrument: InstrumentUi::default(),
            status: None,
        };
        ui.center_pitch();
        ui
    }

    /// Scrolls so the cursor row is in the middle (used when it jumps).
    pub fn center_pitch(&mut self) {
        let half = self.grid_rows / 2;
        self.pitch_top = self.cursor_pitch.saturating_add(half).min(127);
    }

    /// Scrolls the least that keeps the cursor row visible.
    pub fn ensure_cursor_visible(&mut self) {
        let rows = self.grid_rows.max(1);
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
        let mut ui = UiModel::new();
        ui.grid_rows = 24;
        ui.cursor_pitch = 60;
        ui.center_pitch();
        assert_eq!(ui.pitch_top, 72);
        ui.cursor_pitch = 127;
        ui.center_pitch();
        assert_eq!(ui.pitch_top, 127);
        ui.cursor_pitch = 116;
        ui.center_pitch();
        assert_eq!(ui.pitch_top, 127);
    }
}
