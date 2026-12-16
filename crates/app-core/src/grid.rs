//! Step-grid arithmetic: a step is a 1/16 note.

use project::model::{Note, Pattern};
use project::timing::Tick;

/// Ticks per step (a sixteenth note at PPQ 960).
pub const STEP_TICKS: Tick = 240;

/// Length of a note that a step toggle adds.
pub const NEW_NOTE_TICKS: Tick = STEP_TICKS;

/// Velocity of a note that a step toggle adds.
pub const NEW_NOTE_VELOCITY: u8 = 100;

/// Velocity change of one velocity key press.
pub const VELOCITY_STEP: u8 = 8;

/// Pitch the cursor starts on (C4).
pub const DEFAULT_PITCH: u8 = 60;

/// Steps in a pattern of `length` ticks (rounded up, at least 1).
#[must_use]
pub fn step_count(length: Tick) -> u32 {
    let steps = (length.max(1) + STEP_TICKS - 1) / STEP_TICKS;
    u32::try_from(steps).unwrap_or(u32::MAX)
}

/// The first tick of `step`.
#[must_use]
pub fn step_start(step: u32) -> Tick {
    Tick::from(step) * STEP_TICKS
}

/// The note that starts inside `step` at `pitch`, if any.
#[must_use]
pub fn note_at(pattern: &Pattern, step: u32, pitch: u8) -> Option<&Note> {
    let from = step_start(step);
    pattern
        .notes
        .iter()
        .find(|n| n.pitch == pitch && (from..from + STEP_TICKS).contains(&n.start))
}

/// The highest pitch used in the pattern, if it has notes.
#[must_use]
pub fn highest_pitch(pattern: &Pattern) -> Option<u8> {
    pattern.notes.iter().map(|n| n.pitch).max()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: Tick, pitch: u8) -> Note {
        Note {
            start,
            length: 240,
            pitch,
            velocity: 100,
            ..Note::default()
        }
    }

    #[test]
    fn step_counts_round_up() {
        assert_eq!(step_count(3840), 16);
        assert_eq!(step_count(3841), 17);
        assert_eq!(step_count(1), 1);
        assert_eq!(step_count(0), 1);
        assert_eq!(step_count(1 << 40), u32::MAX);
    }

    #[test]
    fn notes_are_found_by_step_and_pitch() {
        let pattern = Pattern {
            notes: vec![note(0, 60), note(250, 62), note(479, 62)],
            ..Pattern::default()
        };
        assert!(note_at(&pattern, 0, 60).is_some());
        assert!(note_at(&pattern, 0, 61).is_none());
        assert_eq!(note_at(&pattern, 1, 62).map(|n| n.start), Some(250));
        assert!(note_at(&pattern, 2, 62).is_none());
        assert_eq!(highest_pitch(&pattern), Some(62));
        assert_eq!(highest_pitch(&Pattern::default()), None);
        // A note on the first tick of the next step belongs to that step only.
        let pattern = Pattern {
            notes: vec![note(240, 60), note(480, 61)],
            ..Pattern::default()
        };
        assert!(note_at(&pattern, 0, 60).is_none());
        assert!(note_at(&pattern, 1, 60).is_some());
        assert!(note_at(&pattern, 1, 61).is_none());
        assert!(note_at(&pattern, 2, 61).is_some());
    }
}
