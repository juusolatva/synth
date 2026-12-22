//! The Pattern screen: a piano roll with a piano-key column, one row per
//! semitone (highest at the top) and one column per `ticks_per_col` ticks. It
//! draws the window the view model describes (`RollView`); scrolling and
//! zoom belong to app-core.

use app_core::{RollNote, RollView, RulerKind, ViewSnapshot, Viewport, note_name};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use super::{ruler, velocity_lane};

/// Width of the piano-key column ("C#-1 ").
const KEY_WIDTH: u16 = 5;
/// Columns taken by the border.
const BORDER_COLS: u16 = 2;
/// Rows used by the border (2) and the ruler (1).
const CHROME_ROWS: u16 = 3;
/// Bar rows of the velocity lane (its separator line comes on top).
const LANE_ROWS: u8 = 3;

// Only the 16 named colours and attributes: terminal themes remap those and
// keep them readable on their own background, while fixed 256-colour indexes
// can vanish into it (Night Owl's background is close to index 24, for one).
/// Background of the column under the playhead.
const PLAYHEAD_BG: Color = Color::DarkGray;
/// Background of the selection rectangle.
const SELECTION_BG: Color = Color::Blue;
/// Foreground of selected notes.
const SELECTED_FG: Color = Color::Yellow;
/// The cursor on an empty cell: the theme's foreground as a solid block.
const CURSOR_EMPTY: Style = Style::new()
    .add_modifier(Modifier::REVERSED)
    .add_modifier(Modifier::BOLD);

/// The first column of a note.
const NOTE_START: &str = "\u{2588}";
/// The rest of a note.
const NOTE_BODY: &str = "\u{2592}";
/// The cursor on a note.
const CURSOR_NOTE: &str = "\u{2592}";

/// The viewport of a body area of this size.
pub fn viewport(body: Rect) -> Viewport {
    let rows = body
        .height
        .saturating_sub(CHROME_ROWS + 1 + u16::from(LANE_ROWS));
    Viewport {
        roll_cols: body.width.saturating_sub(BORDER_COLS + KEY_WIDTH),
        roll_rows: u8::try_from(rows).unwrap_or(u8::MAX).max(1),
        lane_rows: LANE_ROWS,
        ..Viewport::default()
    }
}

pub fn draw(frame: &mut Frame, area: Rect, view: &ViewSnapshot) {
    let roll = &view.roll;
    let Some(name) = &roll.pattern_name else {
        frame.render_widget(
            Paragraph::new("This song has no pattern.").block(Block::bordered().title("Pattern")),
            area,
        );
        return;
    };
    let title = format!(
        " {name}  {} ticks  snap {}  zoom {}/col ",
        roll.length_ticks, roll.snap_label, roll.ticks_per_col
    );
    let block = Block::bordered().title(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let lane_height = velocity_lane::height(&roll.lane).min(inner.height.saturating_sub(2));
    let [roll_area, lane_area] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(lane_height)]).areas(inner);
    let cols = roll.cols.min(inner.width.saturating_sub(KEY_WIDTH));
    let rows = usize::from(
        roll.rows
            .min(u8::try_from(roll_area.height.saturating_sub(1)).unwrap_or(u8::MAX)),
    );
    let grid = Grid::new(roll, cols);
    let mut lines = vec![ruler::line(&roll.ruler, cols, KEY_WIDTH)];
    for i in 0..rows {
        let Some(pitch) = u8::try_from(i32::from(roll.pitch_top) - i32::try_from(i).unwrap_or(0))
            .ok()
            .filter(|p| *p <= 127)
        else {
            break;
        };
        lines.push(grid.row(pitch));
    }
    frame.render_widget(Paragraph::new(lines), roll_area);
    velocity_lane::draw(frame, lane_area, &roll.lane, (KEY_WIDTH, cols));
}

const fn is_black_key(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

/// The piano key at the left of a row.
fn key_cell(pitch: u8, on_cursor_row: bool) -> Span<'static> {
    let style = match (is_black_key(pitch), on_cursor_row) {
        (_, true) => CURSOR_EMPTY,
        (true, false) => Style::new().fg(Color::White).bg(Color::Black),
        (false, false) => Style::new().fg(Color::Black).bg(Color::Gray),
    };
    let text = format!(
        "{:<width$}",
        note_name(pitch),
        width = usize::from(KEY_WIDTH)
    );
    Span::styled(text, style)
}

/// Brighter for louder notes.
fn velocity_color(velocity: u8) -> Color {
    match velocity {
        0..=47 => Color::Blue,
        48..=95 => Color::Cyan,
        _ => Color::LightCyan,
    }
}

/// A cell of the roll: window column and pitch row.
#[derive(Clone, Copy)]
struct Pos {
    col: u16,
    pitch: u8,
}

/// What a row of the roll needs to draw its columns.
struct Grid<'a> {
    roll: &'a RollView,
    cols: u16,
    /// The bar or beat line of each column.
    lines: Vec<Option<RulerKind>>,
}

impl<'a> Grid<'a> {
    fn new(roll: &'a RollView, cols: u16) -> Self {
        let mut lines = vec![None; usize::from(cols)];
        for mark in &roll.ruler {
            if let Some(slot) = lines.get_mut(usize::from(mark.col)) {
                *slot = Some(mark.kind);
            }
        }
        Self { roll, cols, lines }
    }

    fn row(&self, pitch: u8) -> Line<'static> {
        let roll = self.roll;
        let mut notes: Vec<Option<&RollNote>> = vec![None; usize::from(self.cols)];
        for note in roll.notes.iter().filter(|n| n.pitch == pitch) {
            let end = (note.col + note.width_cols).min(self.cols);
            for slot in notes
                .iter_mut()
                .take(usize::from(end))
                .skip(usize::from(note.col))
            {
                *slot = Some(note);
            }
        }
        let mut spans = vec![key_cell(pitch, pitch == roll.cursor.pitch)];
        spans.extend(
            (0..self.cols).map(|col| self.cell(Pos { col, pitch }, notes[usize::from(col)])),
        );
        Line::from(spans)
    }

    fn cell(&self, at: Pos, note: Option<&RollNote>) -> Span<'static> {
        let (col, on_cursor) = (at.col, self.on_cursor(at));
        if self.is_blank(col, note.is_some() || on_cursor) {
            return Span::raw(" ");
        }
        let (text, style) = match (note, on_cursor) {
            (Some(n), true) => (
                CURSOR_NOTE,
                note_style(n).add_modifier(Modifier::REVERSED | Modifier::BOLD),
            ),
            (None, true) => (" ", CURSOR_EMPTY),
            (Some(n), false) => (note_glyph(n, col), note_style(n)),
            (None, false) => (self.empty_glyph(at), Style::new().fg(Color::DarkGray)),
        };
        let background = if on_cursor { None } else { self.background(at) };
        Span::styled(text, background.map_or(style, |bg| style.bg(bg)))
    }

    fn on_cursor(&self, at: Pos) -> bool {
        let Pos { col, pitch } = at;
        let cursor = self.roll.cursor;
        let Some(start) = cursor.col else {
            return false;
        };
        pitch == cursor.pitch && (start..start + cursor.width_cols).contains(&col)
    }

    /// Past the pattern end nothing is drawn but notes and the cursor.
    fn is_blank(&self, col: u16, occupied: bool) -> bool {
        let past_end = self.roll.end_col.is_some_and(|end| col >= end);
        past_end && !occupied
    }

    /// The selection rectangle, else the playhead column.
    fn background(&self, at: Pos) -> Option<Color> {
        let Pos { col, pitch } = at;
        let selected = self.roll.selection.is_some_and(|s| {
            (s.col_start..s.col_end).contains(&col) && (s.pitch_lo..=s.pitch_hi).contains(&pitch)
        });
        if selected {
            Some(SELECTION_BG)
        } else {
            (self.roll.playhead_col == Some(col)).then_some(PLAYHEAD_BG)
        }
    }

    /// Bar and beat lines, else a dot on the snap lattice of white-key rows.
    fn empty_glyph(&self, at: Pos) -> &'static str {
        let Pos { col, pitch } = at;
        match self.lines[usize::from(col)] {
            Some(RulerKind::Bar) => "\u{2503}",
            Some(RulerKind::Beat) => "\u{2502}",
            None => {
                let tick = self.roll.scroll_tick + i64::from(col) * self.roll.ticks_per_col;
                let on_lattice = tick % self.roll.snap_ticks.max(1) == 0;
                if on_lattice && !is_black_key(pitch) {
                    "\u{b7}"
                } else {
                    " "
                }
            }
        }
    }
}

fn note_glyph(note: &RollNote, col: u16) -> &'static str {
    if col == note.col && !note.cut_left {
        NOTE_START
    } else {
        NOTE_BODY
    }
}

fn note_style(note: &RollNote) -> Style {
    let fg = if note.selected {
        SELECTED_FG
    } else {
        velocity_color(note.velocity)
    };
    Style::new().fg(fg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn black_keys_are_found_by_pitch_class() {
        let black: Vec<u8> = (60..72).filter(|p| is_black_key(*p)).collect();
        assert_eq!(black, [61, 63, 66, 68, 70]);
    }

    #[test]
    fn velocity_colours_change_at_48_and_96() {
        let colour = |v: u8| velocity_color(v);
        assert_eq!(colour(1), Color::Blue);
        assert_eq!(colour(47), Color::Blue);
        assert_eq!(colour(48), Color::Cyan);
        assert_eq!(colour(95), Color::Cyan);
        assert_eq!(colour(96), Color::LightCyan);
        assert_eq!(colour(127), Color::LightCyan);
    }

    #[test]
    fn the_viewport_follows_the_body_size() {
        let v = viewport(Rect::new(0, 0, 120, 36));
        assert_eq!(u16::from(v.roll_rows), 36 - 3 - 1 - 3);
        assert_eq!(v.lane_rows, 3);
        assert_eq!(v.roll_cols, 120 - 2 - 5);
        assert_eq!(viewport(Rect::new(0, 0, 10, 2)).roll_rows, 1);
        assert_eq!(viewport(Rect::new(0, 0, 3, 2)).roll_cols, 0);
    }
}
