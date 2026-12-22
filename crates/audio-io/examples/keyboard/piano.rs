//! The computer-keyboard piano: layout, held keys and gate deadlines.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Two-row piano layout: `a` is C, the row above holds the black keys. `ö`
/// and `ä` are the same physical keys as `;` and `'` on Nordic layouts.
pub const LAYOUT: [(char, u8); 20] = [
    ('a', 0),
    ('w', 1),
    ('s', 2),
    ('e', 3),
    ('d', 4),
    ('f', 5),
    ('t', 6),
    ('g', 7),
    ('y', 8),
    ('h', 9),
    ('u', 10),
    ('j', 11),
    ('k', 12),
    ('o', 13),
    ('l', 14),
    ('p', 15),
    (';', 16),
    ('\'', 17),
    ('ö', 16),
    ('ä', 17),
];

/// Lowercases letters, including non-ASCII ones like `Ö`, so Shift and Caps
/// Lock do not change what a key does.
pub fn fold_case(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteAction {
    On(u8),
    Off(u8),
}

/// How key presses become notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyMode {
    /// Real press and release events (kitty protocol).
    PressRelease,
    /// Presses only: each note lasts this long after the last press or repeat.
    Gate(Duration),
}

/// Keyboard-to-note state: which key holds which note, and gate deadlines.
#[derive(Debug)]
pub struct Piano {
    pub mode: KeyMode,
    /// MIDI note of the `a` key.
    pub base: u8,
    pub down: HashMap<char, (u8, Option<Instant>)>,
}

impl Piano {
    pub fn new(mode: KeyMode) -> Self {
        Self {
            mode,
            base: 60,
            down: HashMap::new(),
        }
    }

    pub fn note_for(&self, key: char) -> Option<u8> {
        let key = fold_case(key);
        LAYOUT
            .iter()
            .find(|(c, _)| *c == key)
            .map(|(_, semis)| self.base.saturating_add(*semis).min(127))
    }

    /// Moves the keyboard by octaves (C1 to C8 on the `a` key). Held notes
    /// keep the pitch they started with.
    pub fn shift_octave(&mut self, octaves: i8) {
        let base = i16::from(self.base) + 12 * i16::from(octaves);
        self.base = base.clamp(24, 108) as u8;
    }

    pub fn press(&mut self, key: char, repeat: bool, now: Instant) -> Option<NoteAction> {
        let note = self.note_for(key)?;
        let key = fold_case(key);
        match self.mode {
            KeyMode::PressRelease => {
                if repeat || self.down.contains_key(&key) {
                    return None;
                }
                self.down.insert(key, (note, None));
                Some(NoteAction::On(note))
            }
            KeyMode::Gate(gate) => {
                if let Some((_, deadline)) = self.down.get_mut(&key) {
                    *deadline = Some(now + gate); // auto-repeat keeps it going
                    return None;
                }
                self.down.insert(key, (note, Some(now + gate)));
                Some(NoteAction::On(note))
            }
        }
    }

    pub fn release(&mut self, key: char) -> Option<NoteAction> {
        let key = fold_case(key);
        if self.mode != KeyMode::PressRelease {
            return None;
        }
        self.down
            .remove(&key)
            .map(|(note, _)| NoteAction::Off(note))
    }

    /// Note-offs for gates that have run out.
    pub fn expire(&mut self, now: Instant) -> Vec<NoteAction> {
        let mut offs = Vec::new();
        self.down.retain(|_, (note, deadline)| match deadline {
            Some(d) if *d <= now => {
                offs.push(NoteAction::Off(*note));
                false
            }
            _ => true,
        });
        offs.sort_by_key(|a| match a {
            NoteAction::On(n) | NoteAction::Off(n) => *n,
        });
        offs
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.down.values().filter_map(|(_, d)| *d).min()
    }

    /// Forgets every held key (after a panic).
    pub fn clear(&mut self) {
        self.down.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_a_chromatic_run_from_c() {
        let p = Piano::new(KeyMode::PressRelease);
        let notes: Vec<u8> = "awsedftgyhujkol"
            .chars()
            .map(|c| p.note_for(c).unwrap())
            .collect();
        assert_eq!(notes, (60..75).collect::<Vec<_>>());
        assert_eq!(p.note_for('A'), Some(60), "caps lock or shift still plays");
        assert_eq!(p.note_for(';'), Some(76));
        assert_eq!(p.note_for('\''), Some(77));
        assert_eq!(p.note_for('ö'), Some(76), "Nordic layouts: same key as ;");
        assert_eq!(p.note_for('Ä'), Some(77));
        assert_eq!(p.note_for('q'), None);
        assert_eq!(p.note_for('z'), None, "z and x are octave keys");
    }

    #[test]
    fn octave_shift_is_clamped_and_held_notes_keep_their_pitch() {
        let now = Instant::now();
        let mut p = Piano::new(KeyMode::PressRelease);
        assert_eq!(p.press('a', false, now), Some(NoteAction::On(60)));
        p.shift_octave(1);
        assert_eq!(
            p.release('a'),
            Some(NoteAction::Off(60)),
            "off for the note that started"
        );
        assert_eq!(p.press('a', false, now), Some(NoteAction::On(72)));
        for _ in 0..10 {
            p.shift_octave(1);
        }
        assert_eq!(p.base, 108);
        assert_eq!(p.note_for('\''), Some(125));
        for _ in 0..20 {
            p.shift_octave(-1);
        }
        assert_eq!(p.base, 24);
    }

    #[test]
    fn press_release_mode() {
        let now = Instant::now();
        let mut p = Piano::new(KeyMode::PressRelease);
        assert_eq!(p.press('a', false, now), Some(NoteAction::On(60)));
        assert_eq!(p.press('a', true, now), None, "repeats are ignored");
        assert_eq!(p.press('a', false, now), None, "already down");
        assert_eq!(p.press('d', false, now), Some(NoteAction::On(64)), "chords");
        assert_eq!(p.release('a'), Some(NoteAction::Off(60)));
        assert_eq!(p.release('a'), None);
        assert_eq!(p.expire(now + Duration::from_secs(60)), vec![], "no gates");
        assert_eq!(p.next_deadline(), None);
        assert_eq!(p.release('d'), Some(NoteAction::Off(64)));
    }

    #[test]
    fn gate_mode_extends_on_repeat_and_expires() {
        let t0 = Instant::now();
        let gate = Duration::from_millis(300);
        let mut p = Piano::new(KeyMode::Gate(gate));
        assert_eq!(p.press('a', false, t0), Some(NoteAction::On(60)));
        assert_eq!(p.press('s', false, t0), Some(NoteAction::On(62)));
        assert_eq!(p.release('a'), None, "no release events in gate mode");
        // Auto-repeat of `a` at 200 ms pushes its gate to 500 ms.
        assert_eq!(p.press('a', false, t0 + Duration::from_millis(200)), None);
        assert_eq!(p.next_deadline(), Some(t0 + gate));
        assert_eq!(p.expire(t0 + Duration::from_millis(299)), vec![]);
        assert_eq!(p.expire(t0 + gate), vec![NoteAction::Off(62)]);
        assert_eq!(p.expire(t0 + Duration::from_millis(499)), vec![]);
        assert_eq!(
            p.expire(t0 + Duration::from_millis(500)),
            vec![NoteAction::Off(60)]
        );
        // After expiry, a new press is a new note.
        assert_eq!(
            p.press('a', false, t0 + Duration::from_secs(1)),
            Some(NoteAction::On(60))
        );
    }

    #[test]
    fn clear_forgets_held_keys() {
        let mut p = Piano::new(KeyMode::Gate(Duration::from_millis(300)));
        let now = Instant::now();
        p.press('a', false, now);
        p.clear();
        assert_eq!(p.next_deadline(), None);
        assert_eq!(p.press('a', false, now), Some(NoteAction::On(60)));
    }
}
