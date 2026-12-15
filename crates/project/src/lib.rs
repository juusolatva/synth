//! The song model: tracks, clips, patterns, notes, patches and the mixer model,
//! plus timing, undo history and compilation to a `Score` for the engine.
//!
//! No audio and no threads live here. See PLAN.md section 4.

pub mod ids;
pub mod patch;
pub mod timing;
