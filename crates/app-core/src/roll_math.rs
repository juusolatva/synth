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
