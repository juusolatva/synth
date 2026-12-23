//! Which pitch each row of the roll stands for, and scrolling over those rows.

use project::model::{MAX_PADS, Note};

/// The highest MIDI pitch.
const TOP_PITCH: u8 = 127;

/// The rows of a roll: what they stand for and how many there is room for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RowWindow {
    pub map: RowMap,
    pub rows: u8,
}

/// The pitches of the roll's rows, in ascending order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowMap {
    /// One row per semitone: the piano roll.
    Chromatic,
    /// One row per listed pitch, the first `len` of `pitches`.
    Listed { pitches: [u8; MAX_PADS], len: u8 },
}

impl RowMap {
    /// The rows of `pitches`, which must be ascending; at most [`MAX_PADS`] of
    /// them are used. Without any pitch it is the chromatic map.
    pub fn listed(pitches: impl IntoIterator<Item = u8>) -> Self {
        let mut list = [0; MAX_PADS];
        let mut len = 0;
        for (slot, pitch) in list.iter_mut().zip(pitches) {
            *slot = pitch;
            len += 1;
        }
        match len {
            0 => Self::Chromatic,
            len => Self::Listed { pitches: list, len },
        }
    }

    /// The number of rows.
    fn len(&self) -> usize {
        match self {
            Self::Chromatic => usize::from(TOP_PITCH) + 1,
            Self::Listed { len, .. } => usize::from(*len),
        }
    }

    /// The index of the top row; 0 also if there were no rows.
    fn last(&self) -> usize {
        self.len().saturating_sub(1)
    }

    /// The row of `pitch`, counted from the lowest; a pitch between rows
    /// belongs to the one below it, one under all rows to the lowest.
    pub fn index(&self, pitch: u8) -> usize {
        match self {
            Self::Chromatic => usize::from(pitch.min(TOP_PITCH)),
            Self::Listed { pitches, .. } => pitches[..self.len()]
                .partition_point(|p| *p <= pitch)
                .saturating_sub(1),
        }
    }

    /// The pitch of row `index` (from the lowest), clamped to the rows.
    pub fn pitch(&self, index: usize) -> u8 {
        let index = index.min(self.last());
        match self {
            Self::Chromatic => u8::try_from(index).unwrap_or(TOP_PITCH),
            Self::Listed { pitches, .. } => pitches[index],
        }
    }

    /// Whether `note`'s pitch has a row.
    pub fn holds(&self, note: &Note) -> bool {
        self.pitch(self.index(note.pitch)) == note.pitch
    }

    /// The pitch `rows` rows above `pitch` (below when negative), or `None`
    /// past either end.
    pub fn offset(&self, pitch: u8, rows: i32) -> Option<u8> {
        let index = i64::try_from(self.index(pitch)).ok()? + i64::from(rows);
        let index = usize::try_from(index).ok()?;
        (index < self.len()).then(|| self.pitch(index))
    }

    /// [`Self::offset`] stopping at the ends.
    pub fn step(&self, pitch: u8, rows: i32) -> u8 {
        let end = if rows < 0 { 0 } else { self.last() };
        self.offset(pitch, rows).unwrap_or_else(|| self.pitch(end))
    }

    /// Whether a listed map shows all its rows in `rows` rows, so that it
    /// never scrolls (and leaves the piano roll's scroll position alone).
    pub fn fits(&self, rows: u8) -> bool {
        matches!(self, Self::Listed { .. }) && self.len() <= usize::from(rows.max(1))
    }

    /// The index of the top row shown when the roll is scrolled to `pitch_top`
    /// and has `rows` rows. A listed map leaves no row empty that it could
    /// fill; the chromatic one is shown from `pitch_top` as it is.
    pub fn top_index(&self, pitch_top: u8, rows: u8) -> usize {
        let last = self.last();
        match self {
            Self::Chromatic => self.index(pitch_top),
            Self::Listed { .. } if self.fits(rows) => last,
            Self::Listed { .. } => self
                .index(pitch_top)
                .max(usize::from(rows.max(1)) - 1)
                .min(last),
        }
    }

    /// The pitches shown in `rows` rows scrolled to `pitch_top`, top to bottom.
    pub fn shown(&self, pitch_top: u8, rows: u8) -> impl Iterator<Item = u8> {
        let top = self.top_index(pitch_top, rows);
        let count = usize::from(rows).min(top + 1);
        (0..count).map(move |row| self.pitch(top - row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pads() -> RowMap {
        RowMap::listed([36, 38, 42, 46, 49])
    }

    #[test]
    fn the_chromatic_map_is_the_pitches_themselves() {
        let map = RowMap::Chromatic;
        assert_eq!(
            (map.index(60), map.pitch(60), map.pitch(500)),
            (60, 60, 127)
        );
        assert_eq!((map.offset(127, 1), map.offset(0, -1)), (None, None));
        assert_eq!((map.step(120, 12), map.step(3, -12)), (127, 0));
        assert!(!map.fits(u8::MAX));
        assert_eq!(map.shown(2, 5).collect::<Vec<_>>(), [2, 1, 0]);
    }

    #[test]
    fn a_listed_map_steps_by_row_and_stops_at_the_ends() {
        let map = pads();
        assert_eq!((map.index(36), map.index(40), map.index(1)), (0, 1, 0));
        let holds = |pitch| {
            map.holds(&Note {
                pitch,
                ..Note::default()
            })
        };
        assert!(holds(42) && !holds(40) && !holds(0));
        assert_eq!((map.offset(36, 1), map.offset(49, 1)), (Some(38), None));
        assert_eq!((map.step(42, 127), map.step(42, -127)), (49, 36));
        assert_eq!(RowMap::listed([]), RowMap::Chromatic);
    }

    #[test]
    fn a_listed_map_that_fits_shows_all_its_rows_from_the_top() {
        let map = pads();
        for top in [0, 36, 60, 127] {
            let shown: Vec<u8> = map.shown(top, 18).collect();
            assert_eq!(shown, [49, 46, 42, 38, 36], "scrolled to {top}");
        }
        assert!(map.fits(5));
        assert!(!map.fits(4));
    }

    #[test]
    fn a_listed_map_that_does_not_fit_fills_its_rows() {
        let map = pads();
        assert_eq!(map.shown(127, 2).collect::<Vec<_>>(), [49, 46]);
        assert_eq!(map.shown(0, 2).collect::<Vec<_>>(), [38, 36]);
    }
}
