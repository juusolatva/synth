//! The Arrangement screen's view model: the visible tracks and clips in
//! columns and eighths of a column, with a braille preview of each clip's
//! notes. No glyphs and no ratatui types.

use project::model::{Clip, Pattern, Track};
use project::timing::{Tick, bar_len_ticks, bar_pos, beat_len_ticks};

use crate::app::App;
use crate::auto_view::AutomationView;
use crate::view_roll::{Columns, RulerMark, ruler_marks};

/// Bit of the dot at (column 0..2, row 0..4) inside a Unicode braille cell
/// (U+2800 plus the mask).
const DOT_BITS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
/// Dot rows of a preview cell.
const DOT_ROWS: i64 = 4;
/// The most pattern repeats of one clip a preview looks at.
const MAX_TILES: i64 = 4096;
/// Beat marks need this many columns per beat, or the ruler is bars only.
const BEAT_MARK_COLS: i64 = 16;

/// One clip that touches the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipView {
    pub id: project::ids::ClipId,
    /// The pattern's name.
    pub label: String,
    /// Start and end in eighths of a column from the window's left edge,
    /// clamped to the window: `0..=8 * cols`.
    pub start_eighths: i32,
    pub end_eighths: i32,
    /// The clip starts before the window / ends after it.
    pub cut_left: bool,
    pub cut_right: bool,
    pub muted: bool,
    /// The clip under the cursor.
    pub selected: bool,
    /// One braille dot mask per column from `start_eighths / 8` to the
    /// column holding `end_eighths`: the notes, tiled over the pattern
    /// length and shifted by the clip's offset.
    pub preview: Vec<u8>,
}

/// One track row of the arrangement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackRowView {
    /// Index into the song's tracks.
    pub index: usize,
    pub name: String,
    /// The track's palette index; the frontend maps it to a colour.
    pub colour: u8,
    pub muted: bool,
    pub soloed: bool,
    /// The cursor is on this track.
    pub selected: bool,
    pub clips: Vec<ClipView>,
}

/// The Arrangement screen (built only while it is shown).
#[derive(Debug, Clone, PartialEq)]
pub struct ArrangementView {
    pub ticks_per_col: Tick,
    pub scroll_tick: Tick,
    pub cols: u16,
    pub snap_label: &'static str,
    /// Bar marks, and beat marks when zoomed in far enough.
    pub ruler: Vec<RulerMark>,
    /// The visible track rows, from `row_top`.
    pub tracks: Vec<TrackRowView>,
    pub row_top: usize,
    /// Index into the song's tracks.
    pub cursor_row: usize,
    /// `None` when the cursor tick is scrolled out of the window (follow).
    pub cursor_col: Option<u16>,
    pub playhead_col: Option<u16>,
    /// The loop as window columns `(start, end)`, end exclusive. Not
    /// clamped: a start below 0 or an end past `cols` is off screen.
    pub loop_cols: Option<(i32, i32)>,
    /// The loop as it is, in song ticks, wherever the window is.
    pub loop_ticks: Option<(Tick, Tick)>,
    /// `clip: Lead 1 (bar 3.1, 2 bars)` for the clip under the cursor, or
    /// `no clip`.
    pub clip_status: String,
    pub follow: bool,
    /// The automation panel, while it is open.
    pub automation: Option<AutomationView>,
}

/// `tick` in eighths of a column from the window's left edge, rounded.
fn eighths(columns: Columns, tick: Tick) -> i64 {
    let per_col = columns.ticks_per_col.max(1);
    ((tick - columns.scroll_tick).saturating_mul(8) + per_col / 2).div_euclid(per_col)
}

/// The pitch range of the notes that play, for the preview's four dot rows.
fn pitch_span(pattern: &Pattern) -> Option<(u8, u8)> {
    let mut pitches = pattern
        .notes
        .iter()
        .filter(|n| n.start < pattern.length)
        .map(|n| n.pitch);
    let first = pitches.next()?;
    Some(pitches.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
}

/// The dot row of `pitch`: the highest pitch on the top row; a single pitch
/// sits on the second row.
fn dot_row(pitch: u8, (lo, hi): (u8, u8)) -> usize {
    if hi == lo {
        return 1;
    }
    let span = i64::from(hi - lo);
    let row = (i64::from(hi - pitch) * (DOT_ROWS - 1) + span / 2) / span;
    usize::try_from(row).unwrap_or(0)
}

/// Where a clip's preview cells lie: the clip's first column, the number of
/// columns and the ticks of one dot column (half a column).
struct PreviewCells {
    columns: Columns,
    first_col: i64,
    cells: usize,
}

impl PreviewCells {
    fn half(&self) -> Tick {
        (self.columns.ticks_per_col / 2).max(1)
    }

    /// The tick where the first dot column starts.
    fn origin(&self) -> Tick {
        self.columns.scroll_tick + self.first_col * self.columns.ticks_per_col
    }

    /// Lights the dots of the song ticks `from..to` on dot row `row`.
    fn light(&self, masks: &mut [u8], (from, to): (Tick, Tick), row: usize) {
        let half = self.half();
        let dots = i64::try_from(self.cells * 2).unwrap_or(0);
        let first = (from - self.origin()).div_euclid(half).clamp(0, dots);
        let end = (to - self.origin() + half - 1)
            .div_euclid(half)
            .clamp(0, dots);
        for dot in first..end {
            let (cell, side) = (usize::try_from(dot / 2).unwrap_or(0), (dot % 2) as usize);
            masks[cell] |= DOT_BITS[side][row];
        }
    }
}

/// The braille masks of `clip`'s notes over the cells it covers.
fn clip_preview(pattern: &Pattern, clip: &Clip, cells: &PreviewCells) -> Vec<u8> {
    let mut masks = vec![0u8; cells.cells];
    let Some(span) = pitch_span(pattern) else {
        return masks;
    };
    let length = pattern.length.max(1);
    let shown = cells.columns.shown();
    let from = clip.start.max(shown.start);
    let to = (clip.start + clip.length).min(shown.end);
    // Repeat k of the pattern starts at `origin + k * length`.
    let origin = clip.start - clip.offset;
    let first_tile = (from - origin).div_euclid(length);
    let last_tile = (to - 1 - origin)
        .div_euclid(length)
        .min(first_tile + MAX_TILES);
    for tile in first_tile..=last_tile {
        let base = origin + tile * length;
        for note in pattern.notes.iter().filter(|n| n.start < length) {
            let start = (base + note.start).max(from);
            let end = (base + (note.start + note.length).min(length)).min(to);
            if start < end {
                cells.light(&mut masks, (start, end), dot_row(note.pitch, span));
            }
        }
    }
    masks
}

/// `"1 bar"`, `"4 bars"`, or `"1.5 bars"` for a length that is not whole bars.
fn bars_text(length: Tick, bar: Tick) -> String {
    if length % bar == 0 {
        let n = length / bar;
        return format!("{n} bar{}", if n == 1 { "" } else { "s" });
    }
    let text = format!("{:.2}", length as f64 / bar as f64);
    format!("{} bars", text.trim_end_matches('0').trim_end_matches('.'))
}

impl App {
    /// The clip of the cursor's track that holds the cursor tick.
    pub(crate) fn clip_under_arr_cursor(&self) -> Option<&Clip> {
        let tick = self.ui.arr.cursor_tick;
        let track = self.project.tracks.get(self.ui.arr.row)?;
        track
            .clips
            .iter()
            .find(|c| (c.start..c.start + c.length).contains(&tick))
    }

    fn clip_status(&self) -> String {
        let Some(clip) = self.clip_under_arr_cursor() else {
            return "no clip".to_owned();
        };
        let name = self
            .project
            .patterns
            .iter()
            .find(|p| p.id == clip.pattern)
            .map_or("?", |p| p.name.as_str());
        let ts = self.project.timing.time_signature;
        let at = bar_pos(clip.start, ts);
        let bar = bar_len_ticks(ts);
        let length = bars_text(clip.length, bar);
        format!("clip: {name} (bar {}.{}, {length})", at.bar, at.beat)
    }

    pub(crate) fn arrangement_view(&self) -> ArrangementView {
        let ui = &self.ui.arr;
        let window = self.arr_window();
        let columns = Columns {
            scroll_tick: ui.scroll_tick,
            ticks_per_col: window.ticks_per_col,
            cols: window.cols,
        };
        let ts = self.project.timing.time_signature;
        let beat_cols = beat_len_ticks(ts) / window.ticks_per_col;
        let rows = self.arr_rows();
        let under = self.clip_under_arr_cursor().map(|c| c.id);
        let tracks = self
            .project
            .tracks
            .iter()
            .enumerate()
            .skip(ui.row_top)
            .take(rows)
            .map(|(index, track)| self.track_row((index, track), columns, under))
            .collect();
        let playhead = self.playhead_tick();
        ArrangementView {
            ticks_per_col: window.ticks_per_col,
            scroll_tick: ui.scroll_tick,
            cols: window.cols,
            snap_label: if self.auto_focused() {
                self.auto_snap().label
            } else {
                ui.snap().label()
            },
            ruler: ruler_marks(ts, columns, Tick::MAX, beat_cols >= BEAT_MARK_COLS),
            tracks,
            row_top: ui.row_top,
            cursor_row: ui.row,
            cursor_col: columns
                .shown()
                .contains(&ui.cursor_tick)
                .then(|| columns.col(ui.cursor_tick)),
            playhead_col: columns
                .shown()
                .contains(&playhead)
                .then(|| columns.col(playhead)),
            loop_cols: self
                .project
                .loop_region
                .and_then(|l| loop_cols(columns, l.start, l.end)),
            loop_ticks: self.project.loop_region.map(|l| (l.start, l.end)),
            clip_status: self.clip_status(),
            follow: self.ui.follow,
            automation: self.automation_view(columns),
        }
    }

    fn track_row(
        &self,
        (index, track): (usize, &Track),
        columns: Columns,
        under: Option<project::ids::ClipId>,
    ) -> TrackRowView {
        let shown = columns.shown();
        // Clips are sorted by start and never overlap, so ends are sorted too.
        let first = track
            .clips
            .partition_point(|c| c.start + c.length <= shown.start);
        let clips = track.clips[first..]
            .iter()
            .take_while(|c| c.start < shown.end)
            .filter_map(|c| self.clip_view(c, columns, under == Some(c.id)))
            .collect();
        TrackRowView {
            index,
            name: track.name.clone(),
            colour: track.color,
            muted: track.strip.mute,
            soloed: track.strip.solo,
            selected: index == self.ui.arr.row,
            clips,
        }
    }

    fn clip_view(&self, clip: &Clip, columns: Columns, selected: bool) -> Option<ClipView> {
        let pattern = self
            .project
            .patterns
            .iter()
            .find(|p| p.id == clip.pattern)?;
        let shown = columns.shown();
        let full = i64::from(columns.cols) * 8;
        let start = eighths(columns, clip.start).clamp(0, full);
        let end = eighths(columns, clip.start + clip.length).clamp(0, full);
        let end = end.max((start + 1).min(full));
        let cells = PreviewCells {
            columns,
            first_col: start / 8,
            cells: usize::try_from((end + 7) / 8 - start / 8).unwrap_or(0),
        };
        Some(ClipView {
            id: clip.id,
            label: pattern.name.clone(),
            start_eighths: i32::try_from(start).unwrap_or(0),
            end_eighths: i32::try_from(end).unwrap_or(i32::MAX),
            cut_left: clip.start < shown.start,
            cut_right: clip.start + clip.length > shown.end,
            muted: clip.muted,
            selected,
            preview: clip_preview(pattern, clip, &cells),
        })
    }
}

/// The loop as window columns, or `None` when it is entirely off screen.
fn loop_cols(columns: Columns, start: Tick, end: Tick) -> Option<(i32, i32)> {
    let per_col = columns.ticks_per_col.max(1);
    let first = (start - columns.scroll_tick).div_euclid(per_col);
    let last = (end - columns.scroll_tick + per_col - 1).div_euclid(per_col);
    if last <= 0 || first >= i64::from(columns.cols) {
        return None;
    }
    let to_i32 = |v: i64| i32::try_from(v.clamp(-1_000_000, 1_000_000)).unwrap_or(0);
    Some((to_i32(first), to_i32(last)))
}
