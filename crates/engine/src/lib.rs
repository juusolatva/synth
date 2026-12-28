//! The real-time audio engine: synth voices, sequencer, mixer, effects and
//! offline rendering.
//!
//! This crate never talks to an audio device or a UI. [`Engine::process`] is
//! the same call for live playback and WAV export. See PLAN.md sections 2-5.
//!
//! Real-time rule: nothing reachable from [`Engine::process`] may allocate,
//! free, lock or block (see AGENTS.md). The `tests/realtime.rs` allocation
//! guard enforces this using [`rt::in_audio_scope`].

pub mod build;
mod command;
pub mod crash;
pub mod effects;
mod engine;
mod garbage;
mod instrument;
pub mod live;
mod master;
mod meter;
mod metronome;
pub mod mixer;
pub mod offline;
pub mod rt;
pub mod sequencer;
mod shared;
pub mod state;
pub mod synth;

pub use command::{Command, Event, PadPatchSwap, PatchSwap, TransportCmd};
pub use effects::{Effect, ProcessCtx};
pub use engine::{Engine, EngineHandle, INSTRUMENT_TRACK};
pub use garbage::{GARBAGE_PENDING, GARBAGE_QUEUE_CAPACITY};
pub use instrument::{BeatClock, Instrument, NoteEvent, TimedEvent};
pub use meter::{MeterBank, MeterReading, MeterSlot};
pub use shared::{EngineShared, StreamErrorCode};

/// Frames per internal control block. Commands are drained only at these
/// boundaries so output is identical for any device callback size (PLAN.md 2.2).
pub const BLOCK_FRAMES: usize = dsp::BLOCK;

/// Capacity of the UI-to-engine command queue (PLAN.md 2.2).
pub const COMMAND_QUEUE_CAPACITY: usize = 4096;

/// Capacity of the engine-to-UI event queue.
pub const EVENT_QUEUE_CAPACITY: usize = 1024;

/// Most commands applied per block, so a flood cannot stall one callback.
pub const MAX_COMMANDS_PER_BLOCK: usize = 512;

/// Engine construction parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineConfig {
    /// Device sample rate in Hz. Never hardcoded; always taken from the device.
    pub sample_rate: u32,
}
