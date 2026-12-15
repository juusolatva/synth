//! Held keys for mono mode, newest last (last-note priority, PLAN.md 3.2).

const CAPACITY: usize = 16;

#[derive(Debug, Clone, Default)]
pub(crate) struct NoteStack {
    notes: [u8; CAPACITY],
    len: usize,
}

impl NoteStack {
    /// Adds `note` as the newest. A note already held moves to the top. When
    /// full, the oldest note is forgotten.
    pub(crate) fn push(&mut self, note: u8) {
        self.remove(note);
        if self.len == CAPACITY {
            self.notes.copy_within(1.., 0);
            self.len -= 1;
        }
        self.notes[self.len] = note;
        self.len += 1;
    }

    /// Returns whether `note` was held.
    pub(crate) fn remove(&mut self, note: u8) -> bool {
        let Some(i) = self.notes[..self.len].iter().position(|&n| n == note) else {
            return false;
        };
        self.notes.copy_within(i + 1..self.len, i);
        self.len -= 1;
        true
    }

    pub(crate) fn top(&self) -> Option<u8> {
        self.len.checked_sub(1).map(|i| self.notes[i])
    }

    pub(crate) fn clear(&mut self) {
        self.len = 0;
    }

    #[cfg(test)]
    pub(crate) fn as_slice(&self) -> &[u8] {
        &self.notes[..self.len]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_note_priority() {
        let mut s = NoteStack::default();
        assert_eq!(s.top(), None);
        s.push(60);
        s.push(64);
        s.push(67);
        assert_eq!(s.top(), Some(67));
        assert!(s.remove(64));
        assert!(!s.remove(64));
        assert_eq!(s.as_slice(), &[60, 67]);
        s.push(60); // re-press moves it to the top
        assert_eq!(s.as_slice(), &[67, 60]);
        assert!(s.remove(60));
        assert_eq!(s.top(), Some(67));
        s.clear();
        assert_eq!(s.top(), None);
    }

    #[test]
    fn overflow_forgets_the_oldest() {
        let mut s = NoteStack::default();
        for n in 0..20u8 {
            s.push(n);
        }
        assert_eq!(s.as_slice().len(), CAPACITY);
        assert_eq!(s.as_slice()[0], 4);
        assert_eq!(s.top(), Some(19));
    }
}
