//! What a frontend binary needs around `app-core` that is not about drawing or
//! native input: the command line, the sound and MIDI devices, the app's
//! folders, termination signals and the start and end of a session. The TUI
//! and the GUI share it, and it knows no UI crate (PLAN.md 2.1).

pub mod args;
mod audio;
pub mod autosave;
mod devices;
mod dirs;
mod midi;
#[cfg(debug_assertions)]
mod null_audio;
mod plain;
mod session;
pub mod signals;

pub use plain::plain;
pub use session::{Devices, Program, build_app, finish, prepare};
