//! What a pointer cell is over (PLAN.md 6.7, M12b). The per-screen hit-tests
//! (`hit_arr`, `hit_auto`, `hit_mixer`, `hit_roll`, `hit_inst`) are pure functions of the screen's
//! geometry, its view model and one absolute cell, so they see what is drawn.

use project::ids::{ClipId, NoteId, StripId};
use project::timing::Tick;

use crate::channel_page::ChannelRow;
use crate::mixer_layout::MixerHit;
use crate::view::{InstPage, ModCell};

/// The part of a clip under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipPart {
    Body,
    /// The clip's last cell: dragging it resizes.
    End,
}

/// The part of a note under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotePart {
    Body,
    /// The note's last cell: dragging it resizes. Only a note two or more
    /// columns wide has one.
    End,
}

/// The loop's two edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopEnd {
    Start,
    End,
}

/// The part of a Channel page row under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowPart {
    Body,
    /// A cell of the value bar (0 is the first of its cells).
    Bar(u8),
    /// The `x` of an effect or send.
    Remove,
    /// The `on` / `bypassed` of an effect.
    Bypass,
    /// The `pre` / `post` of a send.
    Tap,
}

/// What a cell is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// An empty lane cell: the track row (index into the song's tracks) and
    /// the tick where the cell's column starts.
    ArrCell {
        row: usize,
        tick: Tick,
    },
    ArrClip {
        row: usize,
        id: ClipId,
        part: ClipPart,
        tick: Tick,
    },
    ArrHeader {
        row: usize,
    },
    /// The ruler row, outside the loop markers.
    ArrRuler {
        tick: Tick,
    },
    ArrLoopMarker(LoopEnd),
    /// A lane name of the automation panel: where the lane is among those of
    /// the track.
    AutoLane {
        index: usize,
    },
    /// A point of the shown lane, under the pointer or one column beside it.
    AutoPoint {
        tick: Tick,
    },
    /// Any other cell of the automation graph: the tick where its column
    /// starts and its row, counted from the top.
    AutoGraph {
        tick: Tick,
        row: u16,
    },
    Mixer {
        strip: StripId,
        hit: MixerHit,
    },
    /// An empty grid cell: the tick where its column starts and its pitch.
    RollCell {
        tick: Tick,
        pitch: u8,
    },
    /// A note, at the tick where the pressed column starts.
    RollNote {
        id: NoteId,
        part: NotePart,
        pitch: u8,
        tick: Tick,
    },
    /// A parameter row of the Instrument list outside its value bar: the
    /// index counts parameters, not section headers.
    ParamRow {
        index: usize,
    },
    /// A cell of a parameter's value bar (0 is the first of its cells).
    ParamBar {
        index: usize,
        cell: u8,
    },
    /// A cell of the Mod page's table outside the amounts' bars.
    ModCell {
        cell: ModCell,
    },
    /// A cell of the value bar of a mod slot's amount.
    ModBar {
        slot: u8,
        cell: u8,
    },
    /// A page name in the Instrument screen's top border.
    PageName {
        page: InstPage,
    },
    /// `<` or `>` in the header of a drum track.
    PadArrow {
        next: bool,
    },
    /// A selectable row of the Channel page.
    ChannelRow {
        row: ChannelRow,
        part: RowPart,
    },
    /// The effect editor's `[x]`.
    EditorClose,
    /// The effect editor's `state` line.
    EditorState,
    /// A parameter row of the effect editor outside its value bar.
    EditorRow {
        index: usize,
    },
    /// A cell of the value bar of an editor parameter.
    EditorBar {
        index: usize,
        cell: u8,
    },
}
