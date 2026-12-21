//! UI-only state: what is shown and where the cursor is. Never saved.

use project::ids::{PatternId, TrackId};
use project::patch::PatchSpec;

use crate::arr_state::ArrUi;
use crate::keymap::Mode;
use crate::roll_state::{RollUi, Viewport};
use crate::view::Screen;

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
    pub roll: RollUi,
    pub arr: ArrUi,
    /// Page-flip the view to the playhead while the transport plays.
    pub follow: bool,
    /// What the frontend can show, as it last reported.
    pub viewport: Viewport,
    /// The pattern the roll edits.
    pub pattern: Option<PatternId>,
    /// The explicitly edited track; `None` derives it from the pattern.
    pub track: Option<TrackId>,
    pub picker: Option<Picker>,
    pub help: bool,
    pub command_line: String,
    pub instrument: InstrumentUi,
    /// Message and the time (ms) it expires.
    pub status: Option<(String, u64)>,
    /// The status message reports a failure.
    pub status_error: bool,
}

impl UiModel {
    pub fn new() -> Self {
        let mut ui = Self {
            screen: Screen::Pattern,
            mode: Mode::Normal,
            roll: RollUi::default(),
            arr: ArrUi::default(),
            follow: true,
            viewport: Viewport::default(),
            pattern: None,
            track: None,
            picker: None,
            help: false,
            command_line: String::new(),
            instrument: InstrumentUi::default(),
            status: None,
            status_error: false,
        };
        ui.center_pitch();
        ui
    }

    /// Scrolls so the cursor row is in the middle (used when it jumps).
    pub fn center_pitch(&mut self) {
        self.roll.center_pitch(self.viewport.roll_rows);
    }

    /// Scrolls the least that keeps the cursor row visible.
    pub fn ensure_pitch_visible(&mut self) {
        self.roll.ensure_pitch_visible(self.viewport.roll_rows);
    }
}
