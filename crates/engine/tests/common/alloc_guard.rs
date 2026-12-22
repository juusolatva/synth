//! The counting global allocator of the real-time tests: it counts allocations
//! made inside `engine::rt::in_audio_scope()`, per thread, so parallel tests do
//! not interfere. A test binary includes this with `#[path]` and installs
//! `AudioThreadGuard` as its `#[global_allocator]`.
#![allow(dead_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    static VIOLATIONS: Cell<usize> = const { Cell::new(0) };
}

pub struct AudioThreadGuard;

impl AudioThreadGuard {
    fn check() {
        if engine::rt::in_audio_scope() {
            let _ = VIOLATIONS.try_with(|v| v.set(v.get() + 1));
        }
    }
}

#[allow(unsafe_code)]
// SAFETY: every method forwards to `System` with the caller's arguments
// unchanged; the only addition is a thread-local counter, which never allocates.
unsafe impl GlobalAlloc for AudioThreadGuard {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::check();
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        Self::check();
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        Self::check();
        // SAFETY: same contract as the caller's.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        Self::check();
        // SAFETY: same contract as the caller's.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

/// Allocations and frees made in the audio scope on this thread so far.
pub fn violations() -> usize {
    VIOLATIONS.with(Cell::get)
}
