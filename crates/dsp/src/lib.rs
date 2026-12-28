//! Pure DSP building blocks for the synth, sequencer and mixer.
//!
//! This crate has no dependencies. Constructors may allocate; processing
//! methods never allocate, lock or block, so they are safe on the audio thread.
//! See PLAN.md section 3 (synth) and section 5 (mixer).

pub mod adsr;
pub mod biquad;
pub mod buf;
pub mod cab;
pub mod coeff;
pub mod comb;
pub mod crash;
pub mod db;
pub mod delay_line;
pub mod denormal;
pub mod dynamics;
pub mod lfo;
pub mod limiter;
pub mod noise;
pub mod onepole;
pub mod osc;
pub mod oversample;
pub mod pan;
pub mod pedal;
pub mod pitch;
pub mod ramp;
pub mod resample;
pub mod ride;
pub mod shaper;
pub mod smoothed;
pub mod string;
pub mod svf;
pub mod unison;

pub use buf::{BLOCK, StereoBuf};
