//! What a pointer cell is over (PLAN.md 6.7, M12b). The per-screen hit-tests
//! (`hit_arr`, `hit_mixer`, `hit_roll`, `hit_inst`) are pure functions of the screen's
//! geometry, its view model and one absolute cell, so they see what is drawn.

use project::ids::{ClipId, NoteId, StripId};
use project::timing::Tick;

use crate::mixer_layout::MixerHit;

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
}
