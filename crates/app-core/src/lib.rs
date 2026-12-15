//! Frontend-independent application logic shared by the TUI and the later GUI.
//!
//! Frontends translate native input into [`Action`]s, call [`App::dispatch`],
//! call [`App::tick`] once per frame, and draw from [`App::view`]. This crate
//! never imports ratatui, crossterm or egui (PLAN.md 6.1).

mod app;

pub use app::{
    Action, App, AudioView, FADER_MAX_DB, FADER_MIN_DB, Screen, ViewSnapshot, note_name,
};
