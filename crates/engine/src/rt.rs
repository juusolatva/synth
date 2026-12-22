//! Marks code running on the audio (or offline render) thread.
//!
//! [`Engine::process`](crate::Engine::process) enters an [`AudioScope`] for its
//! whole duration. A test-only global allocator
//! (`tests/common/alloc_guard.rs`, included by the realtime test binaries)
//! checks [`in_audio_scope`] and counts any allocation or free made inside it.
//! The flag is a const-initialised thread-local `Cell<bool>`: reading it never
//! allocates, and parallel test threads do not see each other's flag.

use std::cell::Cell;

thread_local! {
    static IN_AUDIO: Cell<bool> = const { Cell::new(false) };
}

/// True while the current thread is inside [`Engine::process`](crate::Engine::process).
#[must_use]
pub fn in_audio_scope() -> bool {
    IN_AUDIO.try_with(Cell::get).unwrap_or(false)
}

/// Sets the flag for its lifetime and restores the previous value on drop.
/// Public so tests can check that the allocation guard really detects
/// allocations; production code only enters it through `Engine::process`.
#[derive(Debug)]
#[must_use = "the scope ends when this is dropped"]
pub struct AudioScope {
    prev: bool,
}

impl AudioScope {
    pub fn enter() -> Self {
        Self {
            prev: IN_AUDIO.with(|f| f.replace(true)),
        }
    }
}

impl Drop for AudioScope {
    fn drop(&mut self) {
        IN_AUDIO.with(|f| f.set(self.prev));
    }
}
