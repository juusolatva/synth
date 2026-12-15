//! Offline rendering through the same [`Engine::process`] as live playback
//! (PLAN.md 7.3). M6 adds the score, tail detection and the WAV writer.

use crate::Engine;

/// Renders `frames` frames of interleaved stereo by calling
/// [`Engine::process`] with buffers of `callback_frames` frames (the last call
/// may be shorter). Allocates the output up front, outside the audio scope.
///
/// # Panics
/// If `callback_frames` is zero.
pub fn render(engine: &mut Engine, frames: usize, callback_frames: usize) -> Vec<f32> {
    assert!(callback_frames > 0, "callback_frames must be at least 1");
    let mut out = vec![0.0; frames * 2];
    for chunk in out.chunks_mut(callback_frames * 2) {
        engine.process(chunk);
    }
    out
}
