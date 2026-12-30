//! UI-only state: what is shown and where the cursor is. Never saved.

use project::automation::LaneTarget;
use project::ids::synth::ModField;
use project::ids::{PatternId, StripId, TrackId};
use project::library::Unreadable;
use project::patch::Preset;

use crate::arr_state::ArrUi;
use crate::auto_state::AutoUi;
use crate::channel_page::ChannelUi;
use crate::drag::DragState;
use crate::geom::CellRect;
use crate::geom_picker::{PickerGeom, PickerShape};
use crate::help::HelpState;
use crate::keymap::{Mode, Scope};
use crate::mixer_ui::MixerUi;
use crate::own_file::OwnFile;
use crate::param_list::Entry;
use crate::piano::PlayMode;
use crate::pointer::Pointer;
use crate::prompt::Prompt;
use crate::question::Question;
use crate::recover::Offers;
use crate::roll_state::{RollUi, Viewport};
use crate::row_map::{RowMap, RowWindow};
use crate::spot::Spot;
use crate::view::{InstPage, ModCell, Screen};

/// How long a status message stays, in milliseconds.
pub const STATUS_MS: u64 = 4000;

/// One entry of the patch picker.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PickChoice {
    /// Load this preset: onto the synth, or onto the current pad.
    /// Boxed, as the other files are: a preset is large.
    Patch(Box<Preset>),
    /// Load this file of the user's: a sound with exactly its effects, or a
    /// chain of effects.
    Own(OwnFile),
    /// A file in the user's folder that cannot be read; says why.
    Unreadable(Box<Unreadable>),
    /// Make the track a drum track.
    DrumKit,
    /// Make the drum track a synth track.
    Synth,
}

/// What the open picker chooses for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PickerPurpose {
    /// The sound or instrument of the edited track; one choice per item, in
    /// item order.
    Patch(Vec<PickChoice>),
    /// The effect chain for the edited sound; one choice per item.
    Chain(Vec<PickChoice>),
    /// The kind of a new insert on the strip.
    InsertKind(StripId),
    /// The return a new send of the strip goes to.
    SendTarget(StripId),
    /// The key source of the compressor at `index` on the strip.
    Sidechain { strip: StripId, index: u8 },
    /// The parameter of a track to automate; one target per item, in item
    /// order.
    Automation {
        track: TrackId,
        targets: Vec<LaneTarget>,
    },
    /// The source or destination of the Mod page's cell, in this column; one
    /// name per item.
    ModName(ModField),
}

impl PickerPurpose {
    /// The word the overlay's title shows.
    pub(crate) fn title(&self) -> &'static str {
        match self {
            // On a drum track the entry picks the current pad's sound.
            Self::Patch(choices) if choices.contains(&PickChoice::Synth) => "Sound",
            Self::Patch(_) => "Patch",
            Self::Chain(_) => "Effect chain",
            Self::InsertKind(StripId::Channel(_)) => "Effect",
            Self::InsertKind(_) => "Insert",
            Self::SendTarget(_) => "Send to",
            Self::Sidechain { .. } => "Key",
            Self::Automation { .. } => "Param",
            Self::ModName(ModField::From) => "From",
            Self::ModName(ModField::To) => "To",
            Self::ModName(_) => "Scaled by",
        }
    }
}

/// One line of a picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickerItem {
    pub label: String,
    /// A second, dimmer text at the right of the line; empty for none.
    pub detail: String,
}

/// The open picker overlay.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Picker {
    pub purpose: PickerPurpose,
    pub items: Vec<PickerItem>,
    pub selected: usize,
}

impl Picker {
    /// Where it lies on a terminal of `area`.
    pub fn geom(&self, area: CellRect) -> PickerGeom {
        let shape = PickerShape {
            items: self.items.len(),
            selected: self.selected,
            details: self.items.iter().any(|i| !i.detail.is_empty()),
        };
        PickerGeom::new(area, shape)
    }
}

/// The Instrument screen's cursor.
#[derive(Debug, Default)]
pub(crate) struct InstrumentUi {
    /// The selected parameter, counted over the rows of the edited patch
    /// (section headers are not counted).
    pub row: usize,
    /// The first list row shown (headers counted). The keys that move the
    /// selection centre it; the wheel and a click leave it where it is.
    pub first: usize,
    /// The page shown.
    pub page: InstPage,
    /// The Mod page's cursor, apart from `row`, kept across pads and tracks.
    pub cell: ModCell,
    /// The Channel page.
    pub channel: ChannelUi,
}

#[derive(Debug)]
pub(crate) struct UiModel {
    pub screen: Screen,
    pub mode: Mode,
    /// What the letter keys play. Beside `mode`, which a selection, typed
    /// entry and the command line overwrite.
    pub play_mode: PlayMode,
    pub roll: RollUi,
    pub arr: ArrUi,
    /// The automation panel of the Arrangement.
    pub auto: AutoUi,
    /// Page-flip the view to the playhead while the transport plays.
    pub follow: bool,
    /// What the frontend can show, as it last reported.
    pub viewport: Viewport,
    /// The pattern the roll edits.
    pub pattern: Option<PatternId>,
    /// The explicitly edited track; `None` derives it from the pattern.
    pub track: Option<TrackId>,
    pub picker: Option<Picker>,
    /// The typed entry in progress; `Some` exactly while the mode is
    /// `Mode::Text`.
    pub entry: Option<Entry>,
    pub help: Option<HelpState>,
    /// The open question about unsaved changes.
    pub recover: Option<Offers>,
    /// The open question before a file is replaced or deleted.
    pub question: Option<Question>,
    /// What the text of the command line is for, if it is no command.
    pub prompt: Option<Prompt>,
    pub command_line: String,
    pub instrument: InstrumentUi,
    pub mixer: MixerUi,
    /// Message and the time (ms) it expires.
    pub status: Option<(String, u64)>,
    /// The status message reports a failure.
    pub status_error: bool,
    /// Pointer input is handled (the frontend captures the mouse).
    pub mouse: bool,
    /// The frontend is a window, not a terminal.
    pub in_window: bool,
    /// The open pointer drag.
    pub drag: Option<DragState>,
    /// The newest drag position not applied yet (one edit per frame).
    pub pending_drag: Option<Pointer>,
    /// The last left press and its time (ms), for double clicks.
    pub last_click: Option<(Spot, u64)>,
    /// The last left press opened or closed a picker.
    pub click_switched: bool,
    /// A wheel scrolled the view: edits and playback leave it alone until
    /// the next key or a resize.
    pub view_pinned: bool,
    /// The next history gesture key (`drag.rs`).
    pub next_gesture: u64,
}

impl UiModel {
    pub fn new() -> Self {
        let mut ui = Self {
            screen: Screen::Pattern,
            mode: Mode::Normal,
            play_mode: PlayMode::Off,
            roll: RollUi::default(),
            arr: ArrUi::default(),
            auto: AutoUi::default(),
            follow: true,
            viewport: Viewport::default(),
            pattern: None,
            track: None,
            picker: None,
            entry: None,
            help: None,
            recover: None,
            question: None,
            prompt: None,
            command_line: String::new(),
            instrument: InstrumentUi::default(),
            mixer: MixerUi::default(),
            status: None,
            status_error: false,
            mouse: true,
            in_window: false,
            drag: None,
            pending_drag: None,
            last_click: None,
            click_switched: false,
            view_pinned: false,
            next_gesture: 1,
        };
        ui.center_pitch(&RowMap::Chromatic);
        ui
    }

    /// Whether an overlay has the keys.
    pub fn overlay_open(&self) -> bool {
        self.overlay_scope().is_some()
    }

    /// The scope of the overlay that has the keys.
    pub fn overlay_scope(&self) -> Option<Scope> {
        if self.recover.is_some() {
            Some(Scope::Recover)
        } else if self.question.is_some() {
            Some(Scope::Question)
        } else if self.picker.is_some() {
            Some(Scope::Picker)
        } else {
            self.help.is_some().then_some(Scope::Help)
        }
    }

    /// The roll's rows of `map` as the frontend shows them.
    pub(crate) fn row_window(&self, map: RowMap) -> RowWindow {
        RowWindow {
            map,
            rows: self.viewport.roll_rows,
        }
    }

    /// Scrolls so the cursor row is in the middle (used when it jumps).
    pub fn center_pitch(&mut self, map: &RowMap) {
        self.roll.center_row_of(self.row_window(*map));
    }

    /// Scrolls the least that keeps the cursor row visible.
    pub fn ensure_pitch_visible(&mut self, map: &RowMap) {
        self.roll.reveal_row_of(self.row_window(*map));
    }
}
