use std::sync::Arc;

use project::compile::Score;
use project::ids::ParamId;
use project::model::PanLaw;
use project::routing::RoutingTable;
use project::timing::Tick;

use crate::mixer::{InsertSwap, InstrumentSwap, StripRef, StripSwap};
use crate::synth::SynthPatch;

/// A whole compiled patch for one track, boxed so [`Command`] stays small.
/// The engine returns the box through the garbage queue after applying it.
#[derive(Debug, Clone, PartialEq)]
pub struct PatchSwap {
    pub track: u8,
    pub patch: SynthPatch,
}

/// A whole compiled patch for one pad of a track's drum kit, boxed and retired
/// like a [`PatchSwap`].
#[derive(Debug, Clone, PartialEq)]
pub struct PadPatchSwap {
    pub track: u8,
    pub pad: u8,
    pub patch: SynthPatch,
}

/// Transport commands (PLAN.md 2.5, 4.3). Applied at the 64-frame block
/// boundary where they are drained. The loop is not a transport command: it
/// always comes from [`Score::loop_region`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportCmd {
    /// Starts advancing from the current position. No-op if already playing.
    Play,
    /// Stops, releases all notes and returns to the play start: the position
    /// of the last `Play` or the target of the last `Seek` (a `Seek` sets it,
    /// also while playing), whichever came later. If already stopped, returns
    /// to tick 0 instead and the play start is reset to 0. A score swap keeps
    /// the play start at the same tick.
    Stop,
    /// Stops and releases all notes but keeps the position.
    Pause,
    /// Moves the position to this tick (negative is a count-in) and makes it
    /// the play start that `Stop` returns to, also while playing. Notes that
    /// start before it do not sound.
    Seek(Tick),
    /// Like `Play`, after a count-in of this many ticks at the tempo of the
    /// position, rounded up to whole blocks. The position stays where it is
    /// and the song is silent until the count-in ends; `Stop`, `Pause` and
    /// `Seek` end it too. No-op if already playing.
    PlayAfter(Tick),
}

/// Engine-to-UI events (PLAN.md 2.5), polled with
/// [`EngineHandle::poll_event`](crate::EngineHandle::poll_event). `Copy`, no
/// heap. If the queue is full the event is dropped and counted in
/// `EngineShared::dropped_events`. `XRun` and `EventOverflow` arrive with
/// later milestones.
///
/// A `tick` is the playhead when the event's block started; during a count-in,
/// the position minus what is left of it. A `pass` counts the loop wraps since
/// recording started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A score with this `version` is installed.
    ScoreAck(u64),
    /// Playback stopped (`Stop` or `Pause` while playing).
    TransportStopped,
    /// The playhead wrapped at the loop end (one event per wrap). `pass` is
    /// the pass that starts, 0 when not recording.
    LoopWrapped { pass: u32 },
    /// A key went down or up (`vel` 0) while recording and the transport ran.
    /// In a block that starts by wrapping, the note already belongs to the
    /// loop start and the next pass, and comes before that `LoopWrapped`.
    LiveNote {
        tick: Tick,
        pass: u32,
        track: u8,
        pitch: u8,
        vel: u8,
    },
    /// Recording went off: `SetRecording(false)`, a stop, a pause or a seek.
    RecordingEnded { tick: Tick, pass: u32 },
}

/// UI-to-engine messages (PLAN.md 2.5): live notes, panic, parameters (synth,
/// strip, insert and master), patch, pad patch and instrument swaps, pad
/// choke groups, strips, inserts,
/// solo and mute, scores, transport, routing tables and batch brackets.
/// Anything larger
/// than a few words is boxed so this stays <= 32 bytes.
///
/// Not `Clone`: boxed live objects (strips, effects, instruments) cannot be
/// copied. Build a fresh command where a copy is needed.
#[derive(Debug, PartialEq)]
pub enum Command {
    NoteOn {
        track: u8,
        pitch: u8,
        vel: u8,
    },
    NoteOff {
        track: u8,
        pitch: u8,
    },
    /// Release everything immediately (with a short fade, never a click).
    Panic,
    SetParam {
        id: ParamId,
        value: f32,
    },
    /// Lets the automation lanes drive again the parameters that a knob took
    /// over. A `SetParam` for a parameter a lane of the installed score drives
    /// holds that lane off, so the knob is heard, until this command; `Play`,
    /// `Seek`, `Stop` and the commands that change what a slot or an insert
    /// position addresses end the hold too.
    FollowLanes,
    /// Replaces a track's whole patch (structural change or preset load). In
    /// order with the notes around it. Ignored when the track has no
    /// instrument; the box is retired either way.
    SetPatch(Box<PatchSwap>),
    /// Replaces one drum pad's whole patch, in order with the notes around it.
    /// Ignored when the track has no instrument with that pad; the box is
    /// retired either way.
    SetPadPatch(Box<PadPatchSwap>),
    /// Sets the choke group of one drum pad (0 is none), in order with the
    /// notes around it. It acts from the next hit: nothing that rings is cut.
    /// Ignored when the track has no drum kit with that pad.
    SetPadChoke {
        track: u8,
        pad: u8,
        group: u8,
    },
    /// Installs a compiled score. The previous one is retired through the
    /// garbage queue. A score with no tempo or another sample rate than the
    /// engine's is retired and counted in `EngineShared::rejected_scores`.
    SetScore(Arc<Score>),
    Transport(TransportCmd),
    /// The click on every beat while the transport runs, count-in included.
    /// Bars start at tick 0 and are accented. Off at first; `beat_ticks` is
    /// taken as at least a 1/64 note.
    SetMetronome {
        on: bool,
        beat_ticks: u32,
        beats_per_bar: u8,
    },
    /// Starts or stops reporting live notes as [`Event::LiveNote`].
    SetRecording(bool),
    /// Installs a routing table (track outputs); the previous one is retired
    /// through the garbage queue.
    SetRouting(Box<RoutingTable>),
    /// Installs or replaces a track instrument. The replaced one and the
    /// emptied shell are retired.
    SetInstrument(Box<InstrumentSwap>),
    /// Installs or replaces a strip (its inserts and sends are inside).
    AddStrip(Box<StripSwap>),
    /// Removes a track or return strip (a track's instrument goes with it).
    /// The master cannot be removed; a missing strip is ignored.
    RemoveStrip(StripRef),
    /// Inserts an effect at `slot` of a strip. Rejected whole when the strip
    /// is missing or has eight inserts.
    InsertEffect(Box<InsertSwap>),
    RemoveInsert {
        strip: StripRef,
        slot: u8,
    },
    MoveInsert {
        strip: StripRef,
        from: u8,
        to: u8,
    },
    SetSolo {
        strip: StripRef,
        on: bool,
    },
    SetMute {
        strip: StripRef,
        on: bool,
    },
    SetSoloSafe {
        strip: StripRef,
        on: bool,
    },
    SetPanLaw(PanLaw),
    /// Ends a mixer setup batch: every strip's mute and pan ramps jump to
    /// the end state of solo, mute, routing and pan law, so a project with a
    /// soloed track starts without the other strips' opening audio. Live
    /// edits never send it (their solo and mute changes ramp).
    SettleMixer,
    /// Opens a batch: the engine applies everything up to the matching
    /// `BatchEnd` in one block, even past `MAX_COMMANDS_PER_BLOCK` (PLAN.md
    /// 2.5). A `BatchBegin` inside a batch does nothing.
    BatchBegin,
    /// Closes the batch opened by `BatchBegin`. Does nothing outside a batch.
    BatchEnd,
}

impl Command {
    /// Whether this changes what a slot or an insert position addresses, so
    /// that a held id could name something else: the engine then ends every
    /// hold.
    #[must_use]
    pub fn renumbers(&self) -> bool {
        matches!(
            self,
            Self::SetInstrument(_)
                | Self::AddStrip(_)
                | Self::RemoveStrip(_)
                | Self::InsertEffect(_)
                | Self::RemoveInsert { .. }
                | Self::MoveInsert { .. }
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn command_is_small() {
        assert!(size_of::<super::Command>() <= 32);
    }
}
