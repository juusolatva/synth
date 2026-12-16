//! Pure DSP building blocks for the synth, sequencer and mixer.
//!
//! This crate has no dependencies. Constructors may allocate; processing
//! methods never allocate, lock or block, so they are safe on the audio thread.
//! See PLAN.md section 3 (synth) and section 5 (mixer).

pub mod adsr;
pub mod biquad;
pub mod buf;
pub mod db;
pub mod denormal;
pub mod lfo;
pub mod limiter;
pub mod noise;
pub mod osc;
pub mod pan;
pub mod pitch;
pub mod ramp;
pub mod smoothed;
pub mod svf;

pub use buf::{BLOCK, StereoBuf};
