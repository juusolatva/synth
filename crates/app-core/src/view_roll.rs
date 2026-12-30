//! The piano roll's view model: the visible window of the edited pattern, in
//! columns and pitch rows (no ticks to convert in the frontend).

use project::ids::NoteId;
use project::model::{Note, Pattern};
use project::timing::{Tick, bar_len_ticks, beat_len_ticks, snap_floor};

use crate::app::App;
use crate::roll_math::{SelRect, Window, visible_range};
use crate::row_map::RowMap;
use crate::snap::SNAPS;

/// What a ruler mark stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RulerKind {
    Bar,
    Beat,
}

/// A bar or beat line inside the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulerMark {
    pub col: u16,
    pub kind: RulerKind,
    /// The bar number (from 1) or the beat number inside the bar (from 2).
    pub label: String,
}

/// One pitch row of the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollRow {
    pub pitch: u8,
    /// The text of the key column.
    pub label: String,
    /// A drum pad that its channel mutes.
    pub muted: bool,
}

/// What the drum grid of a drum track adds to the roll. Its rows are the
/// kit's pads and every note is one column wide, at its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrumGrid {
    /// The edited track has no clip of the pattern, so it does not sound.
    pub no_clip: bool,
    /// Notes of the pattern on pitches without a pad; they are not shown.
    pub outside: usize,
}

/// One note of the visible window, in window columns and pitch rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RollNote {
    pub id: NoteId,
    /// Where the note starts, in pattern ticks (a column may hold several
    /// starts at a coarse zoom).
    pub start_ticks: Tick,
    /// Where it ends, in pattern ticks, for a frontend finer than a column.
    pub end_ticks: Tick,
    pub col: u16,
    /// At least 1, and never past the right edge.
    pub width_cols: u16,
    /// Rows below the top row.
    pub row: u8,
    pub pitch: u8,
    pub velocity: u8,
    pub selected: bool,
    /// The note starts before the window's left edge.
    pub cut_left: bool,
    /// The note ends after the window's right edge.
    pub cut_right: bool,
}

/// The cursor cell: `width_cols` wide (one snap, at least one column; always
/// one in the drum grid).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorView {
    /// `None` when the cursor's tick (in the drum grid, the hit it is on) is
    /// outside the window (it was scrolled away): nothing is drawn.
    pub col: Option<u16>,
    pub width_cols: u16,
    pub pitch: u8,
    /// Velocity of the note under the cursor.
    pub note_velocity: Option<u8>,
}

/// The selection rectangle, clipped to the window: columns
/// `col_start..col_end` (exclusive) and the pitches `pitch_lo..=pitch_hi`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionView {
    pub col_start: u16,
    pub col_end: u16,
    pub pitch_lo: u8,
    pub pitch_hi: u8,
}

/// The velocity lane under the roll: one bar per window column.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LaneView {
    /// Rows of the lane (0 while the frontend shows none).
    pub rows: u8,
    /// Per column, the bar height in eighths of a row: `0..=8 * rows`, the
    /// loudest note that starts in the column (0 when none). Empty when
    /// `rows` is 0.
    pub bars: Vec<u8>,
    /// The column of the note under the cursor, if it starts in the window.
    pub selected_col: Option<u16>,
    /// Whether the lane has the keys.
    pub focused: bool,
}

/// The piano roll of the Pattern screen.
#[derive(Debug, Clone, PartialEq)]
pub struct RollView {
    /// `None` when the project has no pattern.
    pub pattern_name: Option<String>,
    pub length_ticks: Tick,
    /// Grid size of the cursor, in ticks, and its label (`1/16`).
    pub snap_ticks: Tick,
    pub snap_label: &'static str,
    /// Left edge of the window and its size: `cols` columns of
    /// `ticks_per_col` ticks.
    pub scroll_tick: Tick,
    pub cols: u16,
    pub ticks_per_col: Tick,
    /// The highest pitch the view shows and how many rows it has room for.
    pub pitch_top: u8,
    pub rows: u8,
    /// The rows shown, top to bottom; there may be fewer than `rows`.
    pub row_list: Vec<RollRow>,
    /// Bar and beat lines before the pattern end, by column.
    pub ruler: Vec<RulerMark>,
    /// The column where the pattern ends, if that is inside the window.
    pub end_col: Option<u16>,
    /// The notes that touch the window, sorted by (column, pitch).
    pub notes: Vec<RollNote>,
    pub cursor: CursorView,
    pub selection: Option<SelectionView>,
    pub lane: LaneView,
    /// The playhead's column, when it is inside a clip of the edited pattern
    /// on the edited track and inside the window.
    pub playhead_col: Option<u16>,
    /// The pattern tick it is at, while `playhead_col` is there.
    pub playhead_tick: Option<Tick>,
    pub follow: bool,
    /// Set on a drum track: the view is the step grid.
    pub drum: Option<DrumGrid>,
}

/// How a window maps ticks to columns.
#[derive(Clone, Copy)]
pub(crate) struct Columns {
    pub scroll_tick: Tick,
    pub ticks_per_col: Tick,
    pub cols: u16,
}

impl Columns {
    /// The ticks the window shows.
    pub fn shown(self) -> std::ops::Range<Tick> {
        visible_range(
            self.scroll_tick,
            Window {
                cols: self.cols,
                ticks_per_col: self.ticks_per_col,
            },
        )
    }

    /// The column that holds `tick`, clamped to the window.
    pub fn col(self, tick: Tick) -> u16 {
        let col = (tick - self.scroll_tick).div_euclid(self.ticks_per_col);
        u16::try_from(col.clamp(0, i64::from(self.cols.max(1)) - 1)).unwrap_or(0)
    }

    /// The first column at or after `tick`'s end, clamped to `0..=cols`.
    pub fn end_col(self, tick: Tick) -> u16 {
        let col = (tick - self.scroll_tick + self.ticks_per_col - 1).div_euclid(self.ticks_per_col);
        u16::try_from(col.clamp(0, i64::from(self.cols))).unwrap_or(self.cols)
    }
}

impl App {
    /// The pitch rows shown, top to bottom.
    fn row_list(&self, rows: u8) -> Vec<RollRow> {
        self.row_map()
            .shown(self.ui.roll.pitch_top, rows)
            .map(|pitch| RollRow {
                pitch,
                label: self.row_label(pitch),
                muted: self.row_is_muted(pitch),
            })
            .collect()
    }

    /// The cursor cell. In the drum grid it is one column wide, like the hits:
    /// on the hit of its step, else where a new hit would be drawn.
    fn cursor_view(&self, columns: Columns, note: Option<&Note>) -> CursorView {
        let ui = &self.ui.roll;
        let (tick, snap) = (ui.cursor_tick, ui.snap_ticks());
        let shown = columns.shown();
        let (at, width) = if self.edited_kit().is_some() {
            (note.map_or_else(|| snap_floor(tick, snap), |n| n.start), 1)
        } else {
            (tick, snap / columns.ticks_per_col)
        };
        CursorView {
            col: shown.contains(&at).then(|| columns.col(at)),
            width_cols: u16::try_from(width).unwrap_or(1).clamp(1, columns.cols),
            pitch: ui.cursor_pitch,
            note_velocity: note.map(|n| n.velocity),
        }
    }

    pub(crate) fn roll_view(&self) -> RollView {
        let ui = &self.ui.roll;
        let pattern = self.edited_pattern();
        let window = Window {
            cols: self.ui.viewport.roll_cols.max(1),
            ticks_per_col: ui.ticks_per_col(),
        };
        let columns = Columns {
            scroll_tick: ui.scroll_tick,
            ticks_per_col: window.ticks_per_col,
            cols: window.cols,
        };
        let rows = self.ui.viewport.roll_rows.max(1);
        let length = pattern.map_or(0, |p| p.length);
        let selection = self.selection_rect();
        let cursor_note = self.note_under_cursor();
        let row_list = self.row_list(rows);
        let playhead = self
            .roll_playhead_tick()
            .filter(|tick| columns.shown().contains(tick));
        let mut notes = pattern.map_or_else(Vec::new, |p| {
            roll_notes(p, columns, &row_list, &|n| self.is_selected(n, selection))
        });
        let drum = self.drum_grid();
        if drum.is_some() {
            keep_hits(&mut notes);
        }
        notes.sort_by_key(|n| (n.col, n.pitch));
        RollView {
            pattern_name: pattern.map(|p| p.name.clone()),
            length_ticks: length,
            snap_ticks: ui.snap_ticks(),
            snap_label: SNAPS[ui.snap_index.min(SNAPS.len() - 1)].label,
            scroll_tick: ui.scroll_tick,
            cols: window.cols,
            ticks_per_col: window.ticks_per_col,
            pitch_top: row_list.first().map_or(ui.pitch_top, |r| r.pitch),
            rows,
            row_list,
            ruler: ruler_marks(self.project.timing.time_signature, columns, length, true),
            end_col: (length > ui.scroll_tick && columns.end_col(length) < window.cols)
                .then(|| columns.end_col(length)),
            notes,
            cursor: self.cursor_view(columns, cursor_note),
            selection: selection.and_then(|rect| selection_view(rect, columns)),
            lane: LaneView {
                focused: ui.lane_focus,
                ..lane_view(
                    pattern.map(|p| (p, self.row_map())),
                    columns,
                    self.ui.viewport.lane_rows,
                    cursor_note.map(|n| n.start),
                )
            },
            playhead_col: playhead.map(|tick| columns.col(tick)),
            playhead_tick: playhead,
            follow: self.ui.follow,
            drum,
        }
    }
}

/// Bar and beat marks (beats only with `with_beats`) between the window's
/// edges and `limit`.
pub(crate) fn ruler_marks(
    time_signature: (u8, u8),
    columns: Columns,
    limit: Tick,
    with_beats: bool,
) -> Vec<RulerMark> {
    let (bar, beat) = (
        bar_len_ticks(time_signature),
        beat_len_ticks(time_signature),
    );
    let step = if with_beats { beat } else { bar };
    let shown = columns.shown();
    let end = shown.end.min(limit);
    let first = shown.start.div_euclid(step) + i64::from(shown.start.rem_euclid(step) != 0);
    (first..)
        .map(|i| i * step)
        .take_while(|tick| *tick < end)
        .map(|tick| {
            let on_bar = tick % bar == 0;
            RulerMark {
                col: columns.col(tick),
                kind: if on_bar {
                    RulerKind::Bar
                } else {
                    RulerKind::Beat
                },
                label: if on_bar {
                    (tick / bar + 1).to_string()
                } else {
                    (tick % bar / beat + 1).to_string()
                },
            }
        })
        .collect()
}

/// The notes of `pattern` that touch the window on one of the `rows`. Notes starting at or after the pattern end never play and are
/// left out.
fn roll_notes(
    pattern: &Pattern,
    columns: Columns,
    rows: &[RollRow],
    is_selected: &dyn Fn(&Note) -> bool,
) -> Vec<RollNote> {
    let shown = columns.shown();
    pattern
        .notes
        .iter()
        .filter(|n| n.start < pattern.length)
        .filter(|n| n.start < shown.end && n.start + n.length > shown.start)
        .filter_map(|n| {
            let row = rows.iter().position(|r| r.pitch == n.pitch)?;
            let row = u8::try_from(row).ok()?;
            let col = columns.col(n.start);
            let end = columns.end_col(n.start + n.length).max(col + 1);
            Some(RollNote {
                id: n.id,
                start_ticks: n.start,
                end_ticks: n.start + n.length,
                col,
                width_cols: end - col,
                row,
                pitch: n.pitch,
                velocity: n.velocity,
                selected: is_selected(n),
                cut_left: n.start < shown.start,
                cut_right: n.start + n.length > shown.end,
            })
        })
        .collect()
}

/// Cuts the notes of a window down to the drum grid's hits: those that start
/// in it, one column wide.
fn keep_hits(notes: &mut Vec<RollNote>) {
    notes.retain(|n| !n.cut_left);
    for note in notes {
        note.width_cols = 1;
        note.cut_right = false;
    }
}

/// The velocity lane of `pattern` in `rows` rows: the loudest note start of
/// each column, and the column of the cursor's note (`cursor_note_start`).
/// Notes starting at or after the pattern end or without a row in the map are
/// left out.
fn lane_view(
    pattern: Option<(&Pattern, RowMap)>,
    columns: Columns,
    rows: u8,
    cursor_note_start: Option<Tick>,
) -> LaneView {
    let Some((pattern, map)) = pattern.filter(|_| rows > 0) else {
        return LaneView {
            rows,
            ..LaneView::default()
        };
    };
    let shown = columns.shown();
    let in_window = |start: Tick| shown.contains(&start) && start < pattern.length;
    let full = u32::from(rows) * 8;
    let mut bars = vec![0u8; usize::from(columns.cols)];
    let shown_notes = pattern
        .notes
        .iter()
        .filter(|n| in_window(n.start) && map.holds(n));
    for note in shown_notes {
        // Rounded to the nearest eighth, at least one for any note.
        let eighths = ((u32::from(note.velocity) * full * 2 + 127) / 254).max(1);
        let bar = &mut bars[usize::from(columns.col(note.start))];
        *bar = (*bar).max(u8::try_from(eighths).unwrap_or(u8::MAX));
    }
    LaneView {
        rows,
        bars,
        selected_col: cursor_note_start
            .filter(|start| in_window(*start))
            .map(|start| columns.col(start)),
        focused: false,
    }
}

/// The selection clipped to the window, `None` when it lies wholly outside.
fn selection_view(rect: SelRect, columns: Columns) -> Option<SelectionView> {
    let shown = columns.shown();
    if rect.tick_hi <= shown.start || rect.tick_lo >= shown.end {
        return None;
    }
    let col_start = columns.col(rect.tick_lo);
    Some(SelectionView {
        col_start,
        col_end: columns.end_col(rect.tick_hi).max(col_start + 1),
        pitch_lo: rect.pitch_lo,
        pitch_hi: rect.pitch_hi,
    })
}
