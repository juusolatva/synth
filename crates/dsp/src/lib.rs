//! Pure DSP building blocks for the synth, sequencer and mixer.
//!
//! This crate has no dependencies and never allocates in its processing code,
//! so everything in it is safe to call from the audio thread.
//! See PLAN.md section 3 (synth) and section 5 (mixer).

pub mod db;
