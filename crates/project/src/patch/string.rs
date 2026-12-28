//! The plucked string of a patch (PLAN.md 3.7).

use serde::{Deserialize, Serialize};

use crate::patch_param::STRING_ROWS;

/// The string of a [`SoundModel::String`](super::SoundModel::String) sound. Its
/// ranges and defaults are those of its parameter rows. A file that leaves it
/// out takes the defaults, so they are part of the file format.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StringSpec {
    /// T60 of the fundamental at E2, 0.3..=20 s; higher notes die faster.
    pub decay_s: f32,
    /// How bright the loop keeps the sound, 0..=1.
    pub brightness: f32,
    /// Where the string is picked, 0.02..=0.5 of its length.
    pub pick_pos: f32,
    /// Where the pickup sits, 0.02..=0.45 of the open string.
    pub pickup_pos: f32,
    /// Pick hardness, 0..=1.
    pub hardness: f32,
    /// Palm mute, 0..=1.
    pub mute: f32,
    /// Distance of the two polarisations, 0..=10 cents.
    pub beat_cents: f32,
    /// How unevenly the plucks come, 0..=1.
    pub unevenness: f32,
    /// Level of the open strings ringing along, 0..=1.
    pub ring: f32,
    /// How far a held note turns towards its octave, 0..=1.
    pub feedback: f32,
}

impl Default for StringSpec {
    /// Read from the parameter rows, in their order, so the two cannot differ.
    fn default() -> Self {
        let [
            decay_s,
            brightness,
            pick_pos,
            pickup_pos,
            hardness,
            mute,
            beat_cents,
            unevenness,
            ring,
            feedback,
        ] = STRING_ROWS.map(|row| row.default);
        Self {
            decay_s,
            brightness,
            pick_pos,
            pickup_pos,
            hardness,
            mute,
            beat_cents,
            unevenness,
            ring,
            feedback,
        }
    }
}
