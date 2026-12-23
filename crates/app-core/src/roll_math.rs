//! Pure piano roll arithmetic: no `App`, no UI state.

use std::ops::Range;

use project::model::{Note, Pattern};
use project::timing::Tick;

/// Horizontal extent of the view: `cols` columns of `ticks_per_col` ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub cols: u16,
    pub ticks_per_col: Tick,
}

impl Window {
    /// The ticks the window spans when it starts at `scroll_tick`.
    #[must_use]
    pub fn ticks(self) -> Tick {
        Tick::from(self.cols) * self.ticks_per_col.max(1)
    }
}

/// The note at `pitch` whose `[start, start + length)` contains `tick`; of
/// several, the one that starts last. Notes starting at or after the pattern
/// end are ignored (they never play).
#[must_use]
pub fn note_under(pattern: &Pattern, tick: Tick, pitch: u8) -> Option<&Note> {
    pattern
        .notes
        .iter()
        .filter(|n| n.pitch == pitch && n.start < pattern.length)
        .filter(|n| (n.start..n.start + n.length).contains(&tick))
        .max_by_key(|n| n.start)
}

/// Ticks from `start` until the next note at `pitch` begins or the pattern
/// ends: how long a note starting at `start` may be without overlapping the
/// next one of its pitch. Zero at or past the pattern end.
#[must_use]
pub fn room_after(pattern: &Pattern, start: Tick, pitch: u8) -> Tick {
    let next = pattern
        .notes
        .iter()
        .filter(|n| n.pitch == pitch && n.start > start)
        .map(|n| n.start)
        .min();
    (next.unwrap_or(pattern.length).min(pattern.length) - start).max(0)
}

/// `note` moved by `dt` ticks and `dpitch` semitones, or `None` when that
/// would put its start outside `[0, pattern_length)` or its pitch outside
/// 0..=127.
#[must_use]
pub fn moved(note: &Note, dt: Tick, dpitch: i32, pattern_length: Tick) -> Option<Note> {
    let start = note.start + dt;
    let pitch = u8::try_from(i32::from(note.pitch) + dpitch)
        .ok()
        .filter(|p| *p <= 127)?;
    (0..pattern_length).contains(&start).then(|| Note {
        start,
        pitch,
        ..note.clone()
    })
}

/// Whether two notes of the same pitch sound over a common stretch.
#[must_use]
pub fn same_pitch_overlap(a: &Note, b: &Note) -> bool {
    a.pitch == b.pitch && a.start < b.start + b.length && b.start < a.start + a.length
}

/// Whether placing `placed` would stack a note on another of its pitch: on a
/// note of `pattern` that is not being moved (its id is not among `placed`),
/// or on another placed note. A note that starts at or past the pattern end
/// never sounds, so it blocks nothing.
#[must_use]
pub fn placement_blocked(pattern: &Pattern, placed: &[Note]) -> bool {
    let on_fixed = pattern
        .notes
        .iter()
        .filter(|n| n.start < pattern.length && !placed.iter().any(|p| p.id == n.id))
        .any(|n| placed.iter().any(|p| same_pitch_overlap(n, p)));
    on_fixed
        || placed
            .iter()
            .enumerate()
            .any(|(i, a)| placed[i + 1..].iter().any(|b| same_pitch_overlap(a, b)))
}

/// A selection: whole snap cells in time, inclusive pitches. A note is in it
/// when it starts inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelRect {
    pub tick_lo: Tick,
    /// Exclusive.
    pub tick_hi: Tick,
    pub pitch_lo: u8,
    pub pitch_hi: u8,
}

impl SelRect {
    /// The rectangle between the anchor and the cursor, both cells of
    /// `snap` ticks.
    #[must_use]
    pub fn new(anchor: (Tick, u8), cursor: (Tick, u8), snap: Tick) -> Self {
        Self {
            tick_lo: anchor.0.min(cursor.0),
            tick_hi: anchor.0.max(cursor.0) + snap.max(1),
            pitch_lo: anchor.1.min(cursor.1),
            pitch_hi: anchor.1.max(cursor.1),
        }
    }

    /// Whether `note` starts inside the rectangle.
    #[must_use]
    pub fn contains(&self, note: &Note) -> bool {
        self.overlaps(note.start..note.start + 1, note.pitch)
    }

    /// Whether any of `ticks` at `pitch` is inside the rectangle: for the
    /// ticks of a column, whether its cell is drawn as selected.
    #[must_use]
    pub fn overlaps(&self, ticks: Range<Tick>, pitch: u8) -> bool {
        ticks.start < self.tick_hi
            && ticks.end > self.tick_lo
            && (self.pitch_lo..=self.pitch_hi).contains(&pitch)
    }
}

/// The notes of `pattern` inside `rect`; notes at or past the pattern end
/// never count.
pub fn notes_in(pattern: &Pattern, rect: SelRect) -> impl Iterator<Item = &Note> {
    pattern
        .notes
        .iter()
        .filter(move |n| n.start < pattern.length && rect.contains(n))
}

/// The ticks the window shows from `scroll_tick`.
#[must_use]
pub fn visible_range(scroll_tick: Tick, window: Window) -> Range<Tick> {
    scroll_tick..scroll_tick + window.ticks()
}

/// The scroll that keeps `cursor_tick` at least `margin_cols` columns away
/// from both edges, moving as little as possible. The result is a multiple of
/// the ticks per column and never negative. A margin too wide for the window
/// shrinks to what fits.
#[must_use]
pub fn ensure_visible(
    scroll_tick: Tick,
    cursor_tick: Tick,
    window: Window,
    margin_cols: u16,
) -> Tick {
    let per_col = window.ticks_per_col.max(1);
    let cols = i64::from(window.cols.max(1));
    let margin = i64::from(margin_cols).min((cols - 1) / 2);
    let cursor_col = cursor_tick.div_euclid(per_col);
    let first = scroll_tick.div_euclid(per_col);
    let first = if cursor_col < first + margin {
        cursor_col - margin
    } else if cursor_col > first + cols - 1 - margin {
        cursor_col - (cols - 1 - margin)
    } else {
        first
    };
    first.max(0) * per_col
}

/// The scroll that keeps the column of `pivot_tick` where it was on screen
/// when the zoom changes from `old_per_col` to `new_per_col` ticks per
/// column. A multiple of `new_per_col`, never negative.
#[must_use]
pub fn zoom_scroll_at(
    pivot_tick: Tick,
    scroll_tick: Tick,
    old_per_col: Tick,
    new_per_col: Tick,
) -> Tick {
    let (old, new) = (old_per_col.max(1), new_per_col.max(1));
    let column = (pivot_tick - scroll_tick).div_euclid(old);
    (pivot_tick.div_euclid(new) - column).max(0) * new
}

/// [`zoom_scroll_at`] around the cursor, the keys' zoom.
#[must_use]
pub fn zoom_scroll(
    cursor_tick: Tick,
    scroll_tick: Tick,
    old_per_col: Tick,
    new_per_col: Tick,
) -> Tick {
    zoom_scroll_at(cursor_tick, scroll_tick, old_per_col, new_per_col)
}

/// The first visible row that keeps `row` inside `rows` visible rows,
/// moving as little as possible.
#[must_use]
pub fn ensure_row_visible(top: usize, row: usize, rows: usize) -> usize {
    let rows = rows.max(1);
    if row < top {
        row
    } else if row >= top + rows {
        row + 1 - rows
    } else {
        top
    }
}

/// The scroll of the page that holds `tick`: pages are `window` wide and start
/// at multiples of the window.
#[must_use]
pub fn page_scroll(tick: Tick, window: Window) -> Tick {
    let span = window.ticks().max(1);
    tick.max(0).div_euclid(span) * span
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: Tick, length: Tick, pitch: u8) -> Note {
        Note {
            start,
            length,
            pitch,
            velocity: 100,
            ..Note::default()
        }
    }

    fn pattern(notes: Vec<Note>) -> Pattern {
        Pattern {
            length: 3840,
            notes,
            ..Pattern::default()
        }
    }

    const WIN: Window = Window {
        cols: 40,
        ticks_per_col: 120,
    };

    #[test]
    fn note_under_finds_note_containing_tick() {
        let p = pattern(vec![note(240, 480, 60)]);
        assert!(note_under(&p, 239, 60).is_none());
        assert!(note_under(&p, 240, 60).is_some());
        assert!(note_under(&p, 600, 60).is_some(), "mid-note counts");
        assert!(note_under(&p, 720, 60).is_none(), "the end is exclusive");
        assert!(note_under(&p, 240, 61).is_none(), "other pitch");
    }

    #[test]
    fn note_under_prefers_latest_start() {
        let mut early = note(0, 960, 60);
        early.id = project::ids::NoteId(1);
        let mut late = note(480, 480, 60);
        late.id = project::ids::NoteId(2);
        let p = pattern(vec![late.clone(), early]);
        assert_eq!(note_under(&p, 500, 60).map(|n| n.id), Some(late.id));
        assert_eq!(
            note_under(&p, 100, 60).map(|n| n.id),
            Some(project::ids::NoteId(1))
        );
    }

    #[test]
    fn note_under_and_view_ignore_notes_past_pattern_end() {
        let p = pattern(vec![note(3840, 240, 60), note(4000, 240, 61)]);
        assert!(note_under(&p, 3840, 60).is_none());
        assert!(note_under(&p, 4000, 61).is_none());
    }

    #[test]
    fn room_stops_at_the_next_same_pitch_note_and_the_pattern_end() {
        let p = pattern(vec![note(960, 240, 60), note(480, 240, 61)]);
        // (start, pitch, room): its own start does not count as the next note.
        for (start, pitch, room) in [(0, 60, 960), (0, 62, 3840), (960, 60, 2880), (4000, 62, 0)] {
            assert_eq!(room_after(&p, start, pitch), room, "{start} {pitch}");
        }
    }

    #[test]
    fn placement_is_blocked_by_a_fixed_note_or_a_twin_but_not_by_itself() {
        let mut a = note(0, 480, 60);
        a.id = project::ids::NoteId(1);
        let mut b = note(480, 480, 60);
        b.id = project::ids::NoteId(2);
        let p = pattern(vec![a.clone(), b.clone()]);
        let shifted = |n: &Note, dt| Note {
            start: n.start + dt,
            ..n.clone()
        };
        // Onto the fixed neighbour: blocked; partly over its own old span: fine.
        assert!(placement_blocked(&p, &[shifted(&a, 240)]));
        assert!(!placement_blocked(&p, &[shifted(&a, 0)]));
        // Both move together by one step: they only overlap their old selves.
        assert!(!placement_blocked(
            &p,
            &[shifted(&a, 480), shifted(&b, 480)]
        ));
        // Two placed notes landing on each other.
        assert!(placement_blocked(&p, &[shifted(&a, 480), shifted(&b, 0)]));
        assert!(!placement_blocked(
            &p,
            &[shifted(&a, 0), Note { pitch: 61, ..b }]
        ));
    }

    #[test]
    fn moved_refuses_what_leaves_the_pattern_or_the_pitch_range() {
        // (note start, pitch, dt, dpitch, result): the end is exclusive.
        let cases = [
            (0, 0, -240, 0, None),
            (0, 0, 0, -1, None),
            (0, 0, 240, 1, Some((240, 1))),
            (0, 0, 3840, 0, None),
            (0, 127, 0, 1, None),
        ];
        for (start, pitch, dt, dp, want) in cases {
            let got = moved(&note(start, 240, pitch), dt, dp, 3840).map(|m| (m.start, m.pitch));
            assert_eq!(got, want, "{start} {pitch} {dt} {dp}");
        }
    }

    #[test]
    fn the_selection_covers_whole_cells_between_anchor_and_cursor() {
        let p = pattern(vec![
            note(240, 240, 60),
            note(480, 240, 60),
            note(240, 240, 70),
        ]);
        let rect = SelRect::new((480, 62), (240, 58), 240);
        assert_eq!(
            rect,
            SelRect {
                tick_lo: 240,
                tick_hi: 720,
                pitch_lo: 58,
                pitch_hi: 62
            }
        );
        assert_eq!(notes_in(&p, rect).count(), 2);
        let past = pattern(vec![note(3840, 240, 60)]);
        assert_eq!(
            notes_in(&past, SelRect::new((3840, 60), (3840, 60), 240)).count(),
            0
        );
    }

    #[test]
    fn visible_range_math() {
        assert_eq!(visible_range(0, WIN), 0..4800);
        assert_eq!(visible_range(1200, WIN), 1200..6000);
        assert_eq!(page_scroll(4799, WIN), 0);
        assert_eq!(page_scroll(4800, WIN), 4800);
        assert_eq!(page_scroll(-5, WIN), 0);
    }

    #[test]
    fn ensure_visible_keeps_cursor_inside_with_margin() {
        // Inside the margins: unchanged.
        assert_eq!(ensure_visible(0, 1200, WIN, 2), 0);
        // Past the right margin (column 38 of 0..40, margin 2 allows up to 37).
        let scroll = ensure_visible(0, 38 * 120, WIN, 2);
        assert_eq!(scroll, 120);
        // Left of the left margin, scrolled back.
        assert_eq!(ensure_visible(120 * 10, 120 * 11, WIN, 2), 120 * 9);
        // Never negative.
        assert_eq!(ensure_visible(0, 0, WIN, 2), 0);
        // Every cursor ends up inside the margins, for every start.
        for cursor in (0..20_000).step_by(240) {
            for start in [0, 960, 7200] {
                let scroll = ensure_visible(start, cursor, WIN, 2);
                let col = cursor / 120 - scroll / 120;
                assert!((0..40).contains(&col), "{cursor} from {start}: {scroll}");
                assert_eq!(scroll % 120, 0);
            }
        }
        // A window narrower than the margins still contains the cursor.
        let tiny = Window {
            cols: 3,
            ticks_per_col: 120,
        };
        let scroll = ensure_visible(0, 1200, tiny, 5);
        assert!((0..3).contains(&(1200 / 120 - scroll / 120)));
    }
}
