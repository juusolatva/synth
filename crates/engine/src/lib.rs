//! The real-time audio engine: synth voices, sequencer, mixer, effects and
//! offline rendering.
//!
//! This crate never talks to an audio device or a UI. `Engine::process` (M1)
//! is the same call for live playback and WAV export. See PLAN.md sections 2-5.
//!
//! Real-time rule: nothing reachable from `Engine::process` may allocate,
//! free, lock or block (see AGENTS.md).

/// Frames per internal control block. Commands are drained only at these
/// boundaries so output is identical for any device callback size (PLAN.md 2.2).
pub const BLOCK_FRAMES: usize = 64;

/// Engine construction parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineConfig {
    /// Device sample rate in Hz. Never hardcoded; always taken from the device.
    pub sample_rate: u32,
}
