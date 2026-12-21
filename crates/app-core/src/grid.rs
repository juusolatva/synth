//! Constants of the piano roll's default snap (a 1/16 step) and pitch helpers.

use project::model::Pattern;
use project::timing::Tick;

/// Ticks of the default snap, a sixteenth note at PPQ 960.
pub const STEP_TICKS: Tick = 240;

/// Velocity of a note that a toggle adds.
pub const NEW_NOTE_VELOCITY: u8 = 100;

/// Velocity change of one velocity key press.
pub const VELOCITY_STEP: u8 = 8;

/// Pitch the cursor starts on (C4).
pub const DEFAULT_PITCH: u8 = 60;

/// The highest pitch used in the pattern, if it has notes.
#[must_use]
pub fn highest_pitch(pattern: &Pattern) -> Option<u8> {
    pattern.notes.iter().map(|n| n.pitch).max()
}

#[cfg(test)]
mod tests {
    use project::model::Note;

    use super::*;

    #[test]
    fn the_highest_pitch_is_found() {
        let note = |pitch| Note {
            pitch,
            ..Note::default()
        };
        let pattern = Pattern {
            notes: vec![note(60), note(62), note(61)],
            ..Pattern::default()
        };
        assert_eq!(highest_pitch(&pattern), Some(62));
        assert_eq!(highest_pitch(&Pattern::default()), None);
    }
}
