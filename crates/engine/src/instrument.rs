//! The instrument interface the engine drives (PLAN.md 3.1).

use dsp::StereoBuf;
use project::ids::ParamId;

/// Something that turns timed note events into audio. Boxed once at setup and
/// driven from the audio thread, so every method must be real-time safe.
pub trait Instrument: Send + std::fmt::Debug {
    /// Applies a parameter change immediately (outside the event stream).
    fn set_param(&mut self, id: ParamId, value: f32);
    /// Renders one block, *adding* into `out`. `events` are sorted by frame,
    /// and each takes effect exactly at its frame.
    fn render(&mut self, events: &[TimedEvent], out: &mut StereoBuf);
    /// Releases every note quickly (no click) and forgets held keys.
    fn all_notes_off(&mut self);
}

/// An event at a frame offset inside the current 64-frame block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimedEvent {
    /// `0..BLOCK`. Larger values are treated as the end of the block.
    pub frame: u16,
    pub event: NoteEvent,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NoteEvent {
    /// Velocity 0 is a note-off.
    On {
        pitch: u8,
        vel: u8,
    },
    Off {
        pitch: u8,
    },
    /// Panic: quick release of everything.
    AllOff,
    /// A parameter change, in order with the notes around it.
    Param {
        id: ParamId,
        value: f32,
    },
}
