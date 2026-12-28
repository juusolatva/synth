//! Semantic user intents (PLAN.md 6.1). Frontends map native input to a
//! [`KeyChord`](crate::KeyChord), the [`Keymap`](crate::Keymap) maps that to an
//! [`Action`], and `App::dispatch` carries it out.

use std::fmt;
use std::str::FromStr;

use crate::action_mixer::MIXER_TABLE;

/// One row of an action table: the action, its TOML name and its help text.
pub(crate) type Row = (Action, &'static str, &'static str);

/// What the user wants to do. The TOML name of each action (its `Display`
/// form) is what keymap files and the help overlay use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Action {
    /// Quit, unless the song has unsaved changes (then a status message says so).
    Quit,
    /// Quit at once, even with unsaved changes.
    QuitForce,
    /// Saves to the song's path (`:w` without a name).
    Save,
    ScreenNext,
    ScreenPrev,
    ScreenArrangement,
    ScreenPattern,
    ScreenInstrument,
    ScreenMixer,
    TransportPlayStop,
    TransportPlayFromCursor,
    TransportToStart,
    TransportToggleLoop,
    CursorLeft,
    CursorRight,
    CursorUp,
    CursorDown,
    CursorPageLeft,
    CursorPageRight,
    CursorOctaveUp,
    CursorOctaveDown,
    /// Adds a note at the cursor, or removes the note under it.
    NoteToggle,
    StepDelete,
    StepVelocityUp,
    StepVelocityDown,
    PatternNext,
    PatternPrev,
    PickerOpen,
    PickerUp,
    PickerDown,
    PickerConfirm,
    PickerCancel,
    PickerFirst,
    PickerLast,
    /// Picker: gives the user's own sound or chain another name.
    PickerRename,
    /// Picker: deletes the user's own sound or chain, after a question.
    PickerDelete,
    QuestionYes,
    QuestionNo,
    /// The recovery question: recover the unsaved changes.
    RecoverAccept,
    /// Delete their recovery file.
    RecoverDelete,
    /// Ask again another time.
    RecoverLater,
    HelpToggle,
    HelpNextPage,
    HelpPrevPage,
    HelpDown,
    HelpUp,
    HelpHalfDown,
    HelpHalfUp,
    HelpTop,
    HelpBottom,
    CommandOpen,
    EditUndo,
    EditRedo,
    /// Closes and reopens the audio stream, trying the requested output first.
    /// Reachable from the command line (`:audio-restart`) only.
    AudioRestart,
    /// Instrument screen: the next parameter row.
    ParamNext,
    ParamPrev,
    ParamCoarseUp,
    ParamCoarseDown,
    ParamFineUp,
    ParamFineDown,
    /// Sets the selected parameter to its default.
    ParamDefault,
    /// Opens typed entry for the selected parameter.
    ParamEnterValue,
    /// Sounds the edited track at the cursor pitch for the fixed gate.
    InstrumentAudition,
    /// Instrument screen: to the Channel page, or from it to Sound.
    InstrumentPage,
    /// Instrument screen: between the Sound and Mod pages.
    InstrumentModPage,
    /// Mod page: the column to the left.
    ModColumnPrev,
    ModColumnNext,
    /// Mod page: empties the slot.
    ModClear,
    /// Channel page: the picker of a new effect.
    ChannelAddEffect,
    /// Channel page: the picker of a new send.
    ChannelAddSend,
    /// Instrument screen: saves the sound with its effects as a preset file.
    SoundSave,
    /// Channel page: saves its effects alone as a file.
    ChainSave,
    /// Channel page: the picker of the user's effect chains.
    ChainOpen,
    /// Does nothing; binds a key to nothing so it does not fall through (Visual).
    Noop,
    /// Leaves Visual mode; nothing else in Normal mode.
    NormalMode,
    /// Starts or stops recording the edited track.
    TransportRecord,
    /// The metronome: off, while recording, always.
    MetronomeCycle,
    /// Page-flip scrolling while the transport plays, on or off.
    FollowToggle,
    /// The letter keys play the edited track, or not.
    PianoToggle,
    /// Pattern screen: the letter keys write notes, step by step.
    InsertStart,
    /// Moves note starts to the snap grid.
    PatternQuantize,
    /// Piano roll: the next finer snap (the list runs coarse to fine).
    RollSnapNext,
    /// Piano roll: the next coarser snap.
    RollSnapPrev,
    RollZoomIn,
    RollZoomOut,
    NoteLonger,
    NoteShorter,
    NoteMoveLeft,
    NoteMoveRight,
    NoteMoveUp,
    NoteMoveDown,
    /// Starts or ends a rectangular selection (Visual mode).
    SelectToggle,
    SelectCancel,
    SelectDelete,
    /// Copies the selection and returns to Normal mode.
    Yank,
    Paste,
    /// Gives the velocity lane the keys, or takes them back.
    LaneFocusToggle,
    /// Velocity lane: the cursor to the previous note start.
    LanePrevNote,
    LaneNextNote,
    /// Velocity lane: the note under the cursor (or the selection) louder.
    LaneVelUp,
    LaneVelDown,
    /// Gives the keys back to the piano roll.
    LaneExit,
    /// Arrangement: the cursor one snap earlier.
    ArrLeft,
    ArrRight,
    /// Arrangement: the cursor to the track above.
    ArrUp,
    ArrDown,
    ArrBarLeft,
    ArrBarRight,
    /// Arrangement: the next finer snap (the list runs coarse to fine).
    ArrSnapNext,
    ArrSnapPrev,
    ArrZoomIn,
    ArrZoomOut,
    /// Arrangement: a clip of the current pattern at the cursor.
    ClipNew,
    /// Arrangement: a new empty pattern and a clip of it at the cursor.
    ClipNewPattern,
    /// Arrangement: opens the clip under the cursor in the Pattern screen.
    ClipOpen,
    ClipDelete,
    /// Arrangement: a copy of the clip right after it.
    ClipDuplicate,
    /// Arrangement: the clip under the cursor plays the current pattern.
    ClipSetPattern,
    /// Arrangement: cuts the clip at the cursor in two.
    ClipSplit,
    ClipMoveLeft,
    ClipMoveRight,
    /// Arrangement: the clip to the track above.
    ClipMoveTrackUp,
    ClipMoveTrackDown,
    ClipLonger,
    ClipShorter,
    ClipMute,
    /// Arrangement: a new track with its own copy of the Init patch.
    TrackNew,
    /// Arrangement: mutes or unmutes the highlighted track.
    TrackMute,
    /// Arrangement: solos or unsolos the highlighted track.
    TrackSolo,
    LoopStartHere,
    LoopEndHere,
    /// Arrangement: the playhead to the cursor.
    SeekToCursor,
    /// Arrangement: opens the automation panel and gives it the keys, or
    /// closes it.
    AutoToggle,
    /// Automation panel: the keys back to the clips; the panel stays open.
    AutoBack,
    /// Automation panel: the cursor one of its snaps earlier.
    AutoLeft,
    AutoRight,
    AutoBarLeft,
    AutoBarRight,
    AutoPrevPoint,
    AutoNextPoint,
    AutoPrevLane,
    AutoNextLane,
    /// Automation panel: the next finer snap of its own list.
    AutoSnapNext,
    AutoSnapPrev,
    /// Automation panel: the value of the point at the cursor up a step; a
    /// point is added where there is none.
    AutoUp,
    AutoDown,
    AutoFineUp,
    AutoFineDown,
    /// Automation panel: opens typed entry for the value at the cursor.
    AutoType,
    AutoAdd,
    AutoDelete,
    AutoMoveEarlier,
    AutoMoveLater,
    /// Automation panel: the point holds its value until the next one, or
    /// moves in a line to it.
    AutoHold,
    /// Automation panel: the picker of a parameter to automate.
    AutoPick,
    AutoMute,
    AutoRemoveLane,
    /// Opens the automation of the selected parameter of another screen.
    AutoKnob,
    /// Scrolls the view up three rows, without moving the cursor (the
    /// wheel's keyboard equivalent).
    ViewScrollUp,
    ViewScrollDown,
    /// Scrolls the view four columns left.
    ViewScrollLeft,
    ViewScrollRight,
    // The Mixer actions come last, in `action_mixer::MIXER_TABLE` order.
    MixerStripPrev,
    MixerStripNext,
    MixerAreaNext,
    MixerAreaPrev,
    MixerDown,
    MixerUp,
    MixerFineDown,
    MixerFineUp,
    MixerMinus,
    MixerPlus,
    MixerFineMinus,
    MixerFinePlus,
    MixerZero,
    MixerAlt,
    MixerTrimDown,
    MixerTrimUp,
    MixerMute,
    MixerSolo,
    MixerOutput,
    MixerEdit,
    MixerEnter,
    MixerEditorClose,
    MixerClearClip,
    MixerClearAllClips,
    MixerAdd,
    MixerRemove,
    MixerBypass,
    MixerMoveEarlier,
    MixerMoveLater,
    MixerSidechain,
    MixerAddReturn,
    MixerEditorDown,
    MixerEditorUp,
    MixerEditorCoarseDown,
    MixerEditorCoarseUp,
    MixerEditorFineDown,
    MixerEditorFineUp,
    MixerEditorDefault,
    MixerEditorEnter,
}

/// Which `App::dispatch_*` handler carries an action out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActionKind {
    Global,
    Pattern,
    Arrangement,
    Instrument,
    Mixer,
    Automation,
}

/// `(action, TOML name, description for the help overlay)`, in declaration
/// order. The Mixer actions are in `action_mixer::MIXER_TABLE`, which follows.
const TABLE: [(Action, &str, &str); 162] = [
    (Action::Quit, "quit", "Quit (not with unsaved changes)"),
    (
        Action::QuitForce,
        "quit.force",
        "Quit at once (changes can be recovered)",
    ),
    (Action::Save, "save", "Save the song"),
    (Action::ScreenNext, "screen.next", "Next screen"),
    (Action::ScreenPrev, "screen.prev", "Previous screen"),
    (
        Action::ScreenArrangement,
        "screen.arrangement",
        "Arrangement screen",
    ),
    (Action::ScreenPattern, "screen.pattern", "Pattern screen"),
    (
        Action::ScreenInstrument,
        "screen.instrument",
        "Instrument screen",
    ),
    (Action::ScreenMixer, "screen.mixer", "Mixer screen"),
    (
        Action::TransportPlayStop,
        "transport.play_stop",
        "Play / stop",
    ),
    (
        Action::TransportPlayFromCursor,
        "transport.play_from_cursor",
        "Play from the cursor",
    ),
    (
        Action::TransportToStart,
        "transport.to_start",
        "Go to the start",
    ),
    (
        Action::TransportToggleLoop,
        "transport.toggle_loop",
        "Loop on / off",
    ),
    (Action::CursorLeft, "cursor.left", "Cursor left"),
    (Action::CursorRight, "cursor.right", "Cursor right"),
    (Action::CursorUp, "cursor.up", "Cursor up one semitone"),
    (
        Action::CursorDown,
        "cursor.down",
        "Cursor down one semitone",
    ),
    (
        Action::CursorPageLeft,
        "cursor.page_left",
        "Cursor back one bar",
    ),
    (
        Action::CursorPageRight,
        "cursor.page_right",
        "Cursor forward one bar",
    ),
    (
        Action::CursorOctaveUp,
        "cursor.octave_up",
        "Cursor up one octave",
    ),
    (
        Action::CursorOctaveDown,
        "cursor.octave_down",
        "Cursor down one octave",
    ),
    (Action::NoteToggle, "note.toggle", "Toggle the note"),
    (Action::StepDelete, "step.delete", "Delete the note"),
    (Action::StepVelocityUp, "step.velocity_up", "Velocity up"),
    (
        Action::StepVelocityDown,
        "step.velocity_down",
        "Velocity down",
    ),
    (Action::PatternNext, "pattern.next", "Next pattern"),
    (Action::PatternPrev, "pattern.prev", "Previous pattern"),
    (
        Action::PickerOpen,
        "picker.open",
        "Choose the track's patch",
    ),
    (Action::PickerUp, "picker.up", "Picker: up"),
    (Action::PickerDown, "picker.down", "Picker: down"),
    (Action::PickerConfirm, "picker.confirm", "Picker: choose"),
    (Action::PickerCancel, "picker.cancel", "Picker: close"),
    (Action::PickerFirst, "picker.first", "Picker: first row"),
    (Action::PickerLast, "picker.last", "Picker: last row"),
    (
        Action::PickerRename,
        "picker.rename",
        "Picker: rename yours",
    ),
    (
        Action::PickerDelete,
        "picker.delete",
        "Picker: delete yours",
    ),
    (Action::QuestionYes, "question.yes", "Question: yes"),
    (Action::QuestionNo, "question.no", "Question: no"),
    (Action::RecoverAccept, "recover.accept", "Recovery: recover"),
    (Action::RecoverDelete, "recover.delete", "Recovery: delete"),
    (Action::RecoverLater, "recover.later", "Recovery: later"),
    (Action::HelpToggle, "help.toggle", "Show / hide this help"),
    (Action::HelpNextPage, "help.next_page", "Help: next page"),
    (
        Action::HelpPrevPage,
        "help.prev_page",
        "Help: previous page",
    ),
    (Action::HelpDown, "help.down", "Help: scroll down"),
    (Action::HelpUp, "help.up", "Help: scroll up"),
    (
        Action::HelpHalfDown,
        "help.half_down",
        "Help: half a page down",
    ),
    (Action::HelpHalfUp, "help.half_up", "Help: half a page up"),
    (Action::HelpTop, "help.top", "Help: top"),
    (Action::HelpBottom, "help.bottom", "Help: bottom"),
    (Action::CommandOpen, "command.open", "Command line"),
    (Action::EditUndo, "edit.undo", "Undo"),
    (Action::EditRedo, "edit.redo", "Redo"),
    (
        Action::AudioRestart,
        "audio.restart",
        "Restart the audio stream",
    ),
    (Action::ParamNext, "param.next", "Next parameter"),
    (Action::ParamPrev, "param.prev", "Previous parameter"),
    (
        Action::ParamCoarseUp,
        "param.coarse_up",
        "Parameter up (coarse)",
    ),
    (
        Action::ParamCoarseDown,
        "param.coarse_down",
        "Parameter down (coarse)",
    ),
    (Action::ParamFineUp, "param.fine_up", "Parameter up (fine)"),
    (
        Action::ParamFineDown,
        "param.fine_down",
        "Parameter down (fine)",
    ),
    (
        Action::ParamDefault,
        "param.default",
        "Parameter to default",
    ),
    (
        Action::ParamEnterValue,
        "param.enter_value",
        "Type a parameter value",
    ),
    (
        Action::InstrumentAudition,
        "instrument.audition",
        "Audition the instrument",
    ),
    (
        Action::InstrumentPage,
        "instrument.page",
        "Channel page and back",
    ),
    (
        Action::InstrumentModPage,
        "instrument.mod_page",
        "Sound / Mod page",
    ),
    (
        Action::ModColumnPrev,
        "mod.column_prev",
        "Mod page: previous column",
    ),
    (
        Action::ModColumnNext,
        "mod.column_next",
        "Mod page: next column",
    ),
    (Action::ModClear, "mod.clear", "Mod page: clear the slot"),
    (
        Action::ChannelAddEffect,
        "channel.add_effect",
        "Add an effect",
    ),
    (
        Action::ChannelAddSend,
        "channel.add_send",
        "Add a send (pads)",
    ),
    (Action::SoundSave, "sound.save", "Save the sound as..."),
    (Action::ChainSave, "chain.save", "Save the effects as..."),
    (Action::ChainOpen, "chain.open", "Load saved effects"),
    (Action::Noop, "noop", "Do nothing"),
    (Action::NormalMode, "normal.mode", "Back to normal mode"),
    (
        Action::TransportRecord,
        "transport.record",
        "Record / stop recording",
    ),
    (
        Action::MetronomeCycle,
        "metronome.cycle",
        "Click: off/rec/on",
    ),
    (Action::FollowToggle, "follow.toggle", "Follow the playhead"),
    (Action::PianoToggle, "piano.toggle", "Piano mode on/off"),
    (Action::InsertStart, "insert.start", "Insert notes by step"),
    (
        Action::PatternQuantize,
        "pattern.quantize",
        "Quantize to the snap",
    ),
    (Action::RollSnapNext, "roll.snap_next", "Snap finer"),
    (Action::RollSnapPrev, "roll.snap_prev", "Snap coarser"),
    (Action::RollZoomIn, "roll.zoom_in", "Zoom in"),
    (Action::RollZoomOut, "roll.zoom_out", "Zoom out"),
    (Action::NoteLonger, "note.longer", "Note longer by a snap"),
    (
        Action::NoteShorter,
        "note.shorter",
        "Note shorter by a snap",
    ),
    (Action::NoteMoveLeft, "note.move_left", "Move note earlier"),
    (Action::NoteMoveRight, "note.move_right", "Move note later"),
    (Action::NoteMoveUp, "note.move_up", "Move note up"),
    (Action::NoteMoveDown, "note.move_down", "Move note down"),
    (
        Action::SelectToggle,
        "select.toggle",
        "Select (visual mode)",
    ),
    (Action::SelectCancel, "select.cancel", "Leave visual mode"),
    (
        Action::SelectDelete,
        "select.delete",
        "Delete the selection",
    ),
    (Action::Yank, "select.yank", "Copy the selection"),
    (Action::Paste, "paste", "Paste at the cursor"),
    (
        Action::LaneFocusToggle,
        "lane.focus",
        "Velocity lane focus on / off",
    ),
    (
        Action::LanePrevNote,
        "lane.prev_note",
        "Lane: previous note",
    ),
    (Action::LaneNextNote, "lane.next_note", "Lane: next note"),
    (Action::LaneVelUp, "lane.vel_up", "Lane: velocity up"),
    (Action::LaneVelDown, "lane.vel_down", "Lane: velocity down"),
    (Action::LaneExit, "lane.exit", "Lane: back to the roll"),
    (Action::ArrLeft, "arr.left", "Cursor one snap earlier"),
    (Action::ArrRight, "arr.right", "Cursor one snap later"),
    (Action::ArrUp, "arr.up", "Cursor to the track above"),
    (Action::ArrDown, "arr.down", "Cursor to the track below"),
    (Action::ArrBarLeft, "arr.bar_left", "Cursor back one bar"),
    (
        Action::ArrBarRight,
        "arr.bar_right",
        "Cursor forward one bar",
    ),
    (Action::ArrSnapNext, "arr.snap_next", "Snap finer"),
    (Action::ArrSnapPrev, "arr.snap_prev", "Snap coarser"),
    (Action::ArrZoomIn, "arr.zoom_in", "Zoom in"),
    (Action::ArrZoomOut, "arr.zoom_out", "Zoom out"),
    (
        Action::ClipNew,
        "clip.new",
        "New clip of the current pattern",
    ),
    (
        Action::ClipNewPattern,
        "clip.new_pattern",
        "New pattern and clip",
    ),
    (Action::ClipOpen, "clip.open", "Open the clip in the roll"),
    (Action::ClipDelete, "clip.delete", "Delete the clip"),
    (
        Action::ClipDuplicate,
        "clip.duplicate",
        "Duplicate the clip",
    ),
    (
        Action::ClipSetPattern,
        "clip.set_pattern",
        "Clip plays the current pattern",
    ),
    (
        Action::ClipSplit,
        "clip.split",
        "Split the clip at the cursor",
    ),
    (Action::ClipMoveLeft, "clip.move_left", "Move clip earlier"),
    (Action::ClipMoveRight, "clip.move_right", "Move clip later"),
    (
        Action::ClipMoveTrackUp,
        "clip.move_track_up",
        "Move clip to the track above",
    ),
    (
        Action::ClipMoveTrackDown,
        "clip.move_track_down",
        "Move clip to the track below",
    ),
    (Action::ClipLonger, "clip.longer", "Clip longer by a snap"),
    (
        Action::ClipShorter,
        "clip.shorter",
        "Clip shorter by a snap",
    ),
    (Action::ClipMute, "clip.mute", "Mute / unmute the clip"),
    (Action::TrackNew, "track.new", "New track"),
    (Action::TrackMute, "track.mute", "Mute / unmute the track"),
    (Action::TrackSolo, "track.solo", "Solo / unsolo the track"),
    (Action::LoopStartHere, "loop.start_here", "Loop starts here"),
    (Action::LoopEndHere, "loop.end_here", "Loop ends here"),
    (
        Action::SeekToCursor,
        "seek.to_cursor",
        "Playhead to the cursor",
    ),
    (
        Action::AutoToggle,
        "automation.toggle",
        "Automation: open / close",
    ),
    (Action::AutoBack, "automation.back", "Back to the clips"),
    (Action::AutoLeft, "automation.left", "Cursor left"),
    (Action::AutoRight, "automation.right", "Cursor right"),
    (
        Action::AutoBarLeft,
        "automation.bar_left",
        "Cursor back one bar",
    ),
    (
        Action::AutoBarRight,
        "automation.bar_right",
        "Cursor forward one bar",
    ),
    (
        Action::AutoPrevPoint,
        "automation.prev_point",
        "Previous point",
    ),
    (Action::AutoNextPoint, "automation.next_point", "Next point"),
    (
        Action::AutoPrevLane,
        "automation.prev_lane",
        "Previous lane",
    ),
    (Action::AutoNextLane, "automation.next_lane", "Next lane"),
    (Action::AutoSnapNext, "automation.snap_next", "Snap finer"),
    (Action::AutoSnapPrev, "automation.snap_prev", "Snap coarser"),
    (Action::AutoUp, "automation.value_up", "Value up"),
    (Action::AutoDown, "automation.value_down", "Value down"),
    (Action::AutoFineUp, "automation.fine_up", "Value up, fine"),
    (
        Action::AutoFineDown,
        "automation.fine_down",
        "Value down, fine",
    ),
    (Action::AutoType, "automation.enter_value", "Type the value"),
    (Action::AutoAdd, "automation.add_point", "Add a point"),
    (
        Action::AutoDelete,
        "automation.delete_point",
        "Delete the point",
    ),
    (
        Action::AutoMoveEarlier,
        "automation.move_earlier",
        "Point earlier",
    ),
    (
        Action::AutoMoveLater,
        "automation.move_later",
        "Point later",
    ),
    (Action::AutoHold, "automation.hold", "Hold / line"),
    (Action::AutoPick, "automation.choose", "Choose parameter"),
    (Action::AutoMute, "automation.mute_lane", "Lane off / on"),
    (
        Action::AutoRemoveLane,
        "automation.delete_lane",
        "Delete the lane",
    ),
    (Action::AutoKnob, "automation.knob", "Automate this"),
    (Action::ViewScrollUp, "view.scroll_up", "Scroll the view up"),
    (
        Action::ViewScrollDown,
        "view.scroll_down",
        "Scroll the view down",
    ),
    (
        Action::ViewScrollLeft,
        "view.scroll_left",
        "Scroll the view left",
    ),
    (
        Action::ViewScrollRight,
        "view.scroll_right",
        "Scroll the view right",
    ),
];

impl Action {
    /// Whether the Instrument screen handles the action (`App::dispatch_instrument`).
    #[must_use]
    pub const fn is_instrument(self) -> bool {
        matches!(
            self,
            Self::ParamNext
                | Self::ParamPrev
                | Self::ParamCoarseUp
                | Self::ParamCoarseDown
                | Self::ParamFineUp
                | Self::ParamFineDown
                | Self::ParamDefault
                | Self::ParamEnterValue
                | Self::InstrumentAudition
                | Self::InstrumentPage
                | Self::InstrumentModPage
        )
    }

    /// Whether the Arrangement screen handles the action (`App::dispatch_arrangement`).
    const fn is_arrangement(self) -> bool {
        matches!(
            self,
            Self::ArrLeft
                | Self::ArrRight
                | Self::ArrUp
                | Self::ArrDown
                | Self::ArrBarLeft
                | Self::ArrBarRight
                | Self::ArrSnapNext
                | Self::ArrSnapPrev
                | Self::ArrZoomIn
                | Self::ArrZoomOut
                | Self::ClipNew
                | Self::ClipNewPattern
                | Self::ClipOpen
                | Self::ClipDelete
                | Self::ClipDuplicate
                | Self::ClipSetPattern
                | Self::ClipSplit
                | Self::ClipMoveLeft
                | Self::ClipMoveRight
                | Self::ClipMoveTrackUp
                | Self::ClipMoveTrackDown
                | Self::ClipLonger
                | Self::ClipShorter
                | Self::ClipMute
                | Self::TrackNew
                | Self::TrackMute
                | Self::TrackSolo
                | Self::LoopStartHere
                | Self::LoopEndHere
                | Self::SeekToCursor
        )
    }

    /// Whether the Mixer screen handles the action (`App::dispatch_mixer`).
    #[must_use]
    pub const fn is_mixer(self) -> bool {
        self as usize >= Self::MixerStripPrev as usize
    }

    /// Whether the automation panel handles the action
    /// (`App::dispatch_automation`).
    #[must_use]
    pub const fn is_automation(self) -> bool {
        self as usize >= Self::AutoToggle as usize && self as usize <= Self::AutoKnob as usize
    }

    /// The handler that carries the action out.
    pub(crate) const fn scope_kind(self) -> ActionKind {
        if self.is_instrument() {
            return ActionKind::Instrument;
        }
        if self.is_mixer() {
            return ActionKind::Mixer;
        }
        if self.is_automation() {
            return ActionKind::Automation;
        }
        match self {
            // The Channel and Mod pages' own keys; Sound has no use for them.
            Self::ChannelAddEffect
            | Self::SoundSave
            | Self::ChainSave
            | Self::ChainOpen
            | Self::ChannelAddSend
            | Self::ModColumnPrev
            | Self::ModColumnNext
            | Self::ModClear => ActionKind::Instrument,
            Self::CursorLeft
            | Self::CursorRight
            | Self::CursorUp
            | Self::CursorDown
            | Self::CursorPageLeft
            | Self::CursorPageRight
            | Self::CursorOctaveUp
            | Self::CursorOctaveDown
            | Self::NoteToggle
            | Self::StepDelete
            | Self::StepVelocityUp
            | Self::StepVelocityDown
            | Self::RollSnapNext
            | Self::RollSnapPrev
            | Self::RollZoomIn
            | Self::RollZoomOut
            | Self::NoteLonger
            | Self::NoteShorter
            | Self::NoteMoveLeft
            | Self::NoteMoveRight
            | Self::NoteMoveUp
            | Self::NoteMoveDown
            | Self::SelectToggle
            | Self::SelectCancel
            | Self::SelectDelete
            | Self::Yank
            | Self::Paste
            | Self::InsertStart
            | Self::PatternQuantize
            | Self::LaneFocusToggle
            | Self::LanePrevNote
            | Self::LaneNextNote
            | Self::LaneVelUp
            | Self::LaneVelDown
            | Self::LaneExit => ActionKind::Pattern,
            _ if self.is_arrangement() => ActionKind::Arrangement,
            _ => ActionKind::Global,
        }
    }

    /// Every action, in declaration order.
    pub const ALL: [Self; TABLE.len() + MIXER_TABLE.len()] = {
        let mut all = [Self::Quit; TABLE.len() + MIXER_TABLE.len()];
        let mut i = 0;
        while i < TABLE.len() {
            all[i] = TABLE[i].0;
            i += 1;
        }
        while i < all.len() {
            all[i] = MIXER_TABLE[i - TABLE.len()].0;
            i += 1;
        }
        all
    };

    fn row(self) -> &'static Row {
        // The tables are in declaration order (a test checks it), so the
        // index is the discriminant.
        let i = self as usize;
        TABLE
            .get(i)
            .unwrap_or_else(|| &MIXER_TABLE[i - TABLE.len()])
    }

    /// The TOML name, e.g. `transport.play_stop`.
    #[must_use]
    pub fn name(self) -> &'static str {
        self.row().1
    }

    /// A short human description for the help overlay.
    #[must_use]
    pub fn description(self) -> &'static str {
        self.row().2
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// An action name that no [`Action`] has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownAction(pub String);

impl fmt::Display for UnknownAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown action '{}'", self.0)
    }
}

impl std::error::Error for UnknownAction {}

impl FromStr for Action {
    type Err = UnknownAction;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        TABLE
            .iter()
            .chain(MIXER_TABLE.iter())
            .find(|row| row.1 == s)
            .map(|row| row.0)
            .ok_or_else(|| UnknownAction(s.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn table_is_in_declaration_order_and_names_are_unique() {
        let rows: Vec<&Row> = TABLE.iter().chain(MIXER_TABLE.iter()).collect();
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row.0 as usize, i, "{} is out of order", row.1);
        }
        let names: HashSet<_> = rows.iter().map(|r| r.1).collect();
        assert_eq!(names.len(), rows.len());
        assert_eq!(Action::ALL.len(), rows.len());
        assert_eq!(Action::NoteToggle as usize, 21, "ALL covers every variant");
        assert_eq!(Action::ViewScrollRight as usize, TABLE.len() - 1);
        assert_eq!(Action::MixerStripPrev as usize, TABLE.len());
        assert_eq!(Action::MixerEditorEnter as usize, rows.len() - 1);
    }

    #[test]
    fn exactly_the_instrument_actions_are_instrument() {
        let expected = [
            Action::ParamNext,
            Action::ParamPrev,
            Action::ParamCoarseUp,
            Action::ParamCoarseDown,
            Action::ParamFineUp,
            Action::ParamFineDown,
            Action::ParamDefault,
            Action::ParamEnterValue,
            Action::InstrumentAudition,
            Action::InstrumentPage,
            Action::InstrumentModPage,
        ];
        for a in Action::ALL {
            assert_eq!(a.is_instrument(), expected.contains(&a), "{a}");
        }
    }

    #[test]
    fn exactly_the_mixer_actions_are_mixer() {
        for a in Action::ALL {
            let in_table = MIXER_TABLE.iter().any(|row| row.0 == a);
            assert_eq!(a.is_mixer(), in_table, "{a}");
        }
    }

    #[test]
    fn names_round_trip() {
        for a in Action::ALL {
            assert_eq!(a.to_string().parse::<Action>(), Ok(a));
            assert!(!a.description().is_empty());
        }
        assert_eq!("transport.play_stop".parse(), Ok(Action::TransportPlayStop));
        assert_eq!(
            "nope".parse::<Action>(),
            Err(UnknownAction("nope".to_owned()))
        );
        assert_eq!(UnknownAction("x".into()).to_string(), "unknown action 'x'");
    }
}
