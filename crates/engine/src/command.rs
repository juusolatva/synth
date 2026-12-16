use std::sync::Arc;

use project::compile::Score;
use project::ids::ParamId;
use project::routing::RoutingTable;
use project::timing::Tick;

use crate::synth::SynthPatch;

/// A whole compiled patch for one track, boxed so [`Command`] stays small.
/// The engine returns the box through the garbage queue after applying it.
#[derive(Debug, Clone, PartialEq)]
pub struct PatchSwap {
    pub track: u8,
    pub patch: SynthPatch,
}

/// Transport commands (PLAN.md 2.5, 4.3). Applied at the 64-frame block
/// boundary where they are drained. The loop is not a transport command: it
/// always comes from [`Score::loop_region`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportCmd {
    /// Starts advancing from the current position. No-op if already playing.
    Play,
    /// Stops, releases all notes and returns to where the last `Play` started.
    /// If already stopped, returns to tick 0 instead.
    Stop,
    /// Stops and releases all notes but keeps the position.
    Pause,
    /// Moves the position to this tick (negative is a count-in). Notes that
    /// start before it do not sound.
    Seek(Tick),
}

/// Engine-to-UI events (PLAN.md 2.5), polled with
/// [`EngineHandle::poll_event`](crate::EngineHandle::poll_event). `Copy`, no
/// heap. If the queue is full the event is dropped and counted in
/// `EngineShared::dropped_events`. `RecordedNote`, `XRun` and `EventOverflow`
/// arrive with later milestones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A score with this `version` is installed.
    ScoreAck(u64),
    /// Playback stopped (`Stop` or `Pause` while playing).
    TransportStopped,
    /// The playhead wrapped at the loop end (one event per wrap).
    LoopWrapped,
}

/// UI-to-engine messages (PLAN.md 2.5). So far: live notes, panic,
/// parameters (synth and master), patch swaps, scores, transport, routing
/// tables and batch brackets; later stages add strip commands. Anything larger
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
    /// Replaces a track's whole patch (structural change or preset load). In
    /// order with the notes around it. Only `INSTRUMENT_TRACK` has an
    /// instrument until M8; the box is retired either way.
    SetPatch(Box<PatchSwap>),
    /// Installs a compiled score. The previous one is retired through the
    /// garbage queue. A score with no tempo or another sample rate than the
    /// engine's is retired and counted in `EngineShared::rejected_scores`.
    SetScore(Arc<Score>),
    Transport(TransportCmd),
    /// Installs a routing table. Until the mixer arrives (stage 3b) the table
    /// is only retired; the previous one is retired through the garbage queue
    /// once there is one.
    SetRouting(Box<RoutingTable>),
    /// Opens a batch: the engine applies everything up to the matching
    /// `BatchEnd` in one block, even past `MAX_COMMANDS_PER_BLOCK` (PLAN.md
    /// 2.5). A `BatchBegin` inside a batch does nothing.
    BatchBegin,
    /// Closes the batch opened by `BatchBegin`. Does nothing outside a batch.
    BatchEnd,
}

#[cfg(test)]
mod tests {
    #[test]
    fn command_is_small() {
        assert!(size_of::<super::Command>() <= 32);
    }
}
