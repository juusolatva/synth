//! The Pattern screen: a step grid with a piano-key column, one row per
//! semitone (highest at the top) and one two-cell column per snap cell. It
//! draws the window the view model describes (`RollView`).

use app_core::{RollView, ViewSnapshot, Viewport, note_name};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

/// Width of the piano-key column ("C#-1 ").
const KEY_WIDTH: u16 = 5;
/// Cells per step.
const CELL_WIDTH: u16 = 2;
/// Columns taken by the border.
const BORDER_COLS: u16 = 2;
/// Rows used by the border (2) and the ruler (1).
const CHROME_ROWS: u16 = 3;

// Only the 16 named colours and attributes: terminal themes remap those and
// keep them readable on their own background, while fixed 256-colour indexes
// can vanish into it (Night Owl's background is close to index 24, for one).
/// Background of the step column under the playhead.
const PLAYHEAD_BG: Color = Color::DarkGray;
/// The cursor on an empty cell: the theme's foreground as a solid block.
const CURSOR_EMPTY: Style = Style::new()
    .add_modifier(Modifier::REVERSED)
    .add_modifier(Modifier::BOLD);

/// Pitch rows that fit in a body area of this size.
pub fn pitch_rows(body: Rect) -> u16 {
    body.height.saturating_sub(CHROME_ROWS)
}

/// Time columns of the roll's window for a body area of this size. A column
/// is half a cell, and every beat adds a separator column (a quarter of the
/// cells), so the window is a little smaller than the width: the view model
/// then never scrolls the cursor out of what is drawn.
pub fn roll_cols(body: Rect) -> u16 {
    let avail = body.width.saturating_sub(BORDER_COLS + KEY_WIDTH);
    avail * CELL_WIDTH * 4 / (CELL_WIDTH * 4 + 1)
}

/// The viewport of a body area of this size.
pub fn viewport(body: Rect) -> Viewport {
    Viewport {
        roll_cols: roll_cols(body),
        roll_rows: u8::try_from(pitch_rows(body)).unwrap_or(u8::MAX).max(1),
        ..Viewport::default()
    }
}

pub fn draw(frame: &mut Frame, area: Rect, view: &ViewSnapshot) {
    let grid = &view.roll;
    let Some(name) = &grid.pattern_name else {
        frame.render_widget(
            Paragraph::new("This song has no pattern.").block(Block::bordered().title("Pattern")),
            area,
        );
        return;
    };
    let title = format!(
        " {name}  {} steps, {} ticks  snap {} ",
        grid.steps(),
        grid.length,
        grid.snap_label
    );
    let block = Block::bordered().title(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let steps = visible_steps(grid, inner.width);
    let rows = usize::from(inner.height.saturating_sub(1));
    let mut lines = vec![ruler(grid, &steps)];
    for i in 0..rows {
        let Some(pitch) = u8::try_from(i32::from(grid.pitch_top) - i32::try_from(i).unwrap_or(0))
            .ok()
            .filter(|p| *p <= 127)
        else {
            break;
        };
        lines.push(row(grid, &steps, pitch));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn step_ticks(grid: &RollView) -> i64 {
    grid.snap_ticks.max(1)
}

fn steps_per_beat(grid: &RollView) -> u32 {
    u32::try_from(grid.beat_ticks / step_ticks(grid)).map_or(1, |n| n.max(1))
}

fn steps_per_bar(grid: &RollView) -> u32 {
    u32::try_from(grid.bar_ticks / step_ticks(grid)).map_or(1, |n| n.max(1))
}

fn cursor_cell(grid: &RollView) -> u32 {
    u32::try_from(grid.cursor_tick.max(0) / step_ticks(grid)).unwrap_or(u32::MAX)
}

/// The steps drawn: from the window's first step as many as fit in `width`
/// (separators included) and in the window, always including the cursor.
fn visible_steps(grid: &RollView, width: u16) -> std::ops::Range<u32> {
    let avail = u32::from(width.saturating_sub(KEY_WIDTH));
    let in_window = i64::from(grid.cols) * grid.ticks_per_col / step_ticks(grid);
    let in_window = u32::try_from(in_window).unwrap_or(u32::MAX).max(1);
    let first = u32::try_from(grid.scroll_tick.max(0) / step_ticks(grid)).unwrap_or(0);
    let fits = steps_that_fit(grid, first, avail).min(in_window);
    let first = first.max((cursor_cell(grid) + 1).saturating_sub(fits));
    first..grid.steps().min(first + fits)
}

/// How many steps from `first` fit in `avail` columns. Every bar or beat
/// start takes a one-column separator. At least one.
fn steps_that_fit(grid: &RollView, first: u32, avail: u32) -> u32 {
    let (per_bar, per_beat) = (steps_per_bar(grid), steps_per_beat(grid));
    let mut used = 0;
    let mut count = 0;
    for step in first.. {
        let separator = u32::from(step.is_multiple_of(per_beat) || step.is_multiple_of(per_bar));
        used += u32::from(CELL_WIDTH) + separator;
        if used > avail {
            break;
        }
        count += 1;
    }
    count.max(1)
}

const fn is_black_key(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

fn separator(grid: &RollView, step: u32) -> Option<Span<'static>> {
    if step.is_multiple_of(steps_per_bar(grid)) {
        Some(Span::styled("\u{2503}", Style::new().fg(Color::Gray)))
    } else if step.is_multiple_of(steps_per_beat(grid)) {
        Some(Span::styled("\u{2502}", Style::new().fg(Color::DarkGray)))
    } else {
        None
    }
}

/// Bar numbers at bar starts, beat numbers at the other beats.
fn ruler(grid: &RollView, steps: &std::ops::Range<u32>) -> Line<'static> {
    let mut spans = vec![Span::raw(" ".repeat(usize::from(KEY_WIDTH)))];
    for step in steps.clone() {
        if separator(grid, step).is_some() {
            spans.push(Span::raw(" "));
        }
        let per_bar = steps_per_bar(grid);
        let per_beat = steps_per_beat(grid);
        let label = if step.is_multiple_of(per_bar) {
            format!("{:<2}", step / per_bar + 1)
        } else if step.is_multiple_of(per_beat) {
            format!("{:<2}", step % per_bar / per_beat + 1)
        } else {
            "  ".to_owned()
        };
        spans.push(Span::styled(label, Style::new().fg(Color::DarkGray)));
    }
    Line::from(spans)
}

fn row(grid: &RollView, steps: &std::ops::Range<u32>, pitch: u8) -> Line<'static> {
    let black = is_black_key(pitch);
    let on_cursor_row = pitch == grid.cursor_pitch;
    let key_style = match (black, on_cursor_row) {
        (_, true) => CURSOR_EMPTY,
        (true, false) => Style::new().fg(Color::White).bg(Color::Black),
        (false, false) => Style::new().fg(Color::Black).bg(Color::Gray),
    };
    let mut spans = vec![Span::styled(
        format!(
            "{:<width$}",
            note_name(pitch),
            width = usize::from(KEY_WIDTH)
        ),
        key_style,
    )];
    let playhead_step = grid
        .playhead
        .map(|t| u32::try_from(t.max(0) / step_ticks(grid)).unwrap_or(u32::MAX));
    for step in steps.clone() {
        spans.extend(separator(grid, step));
        spans.push(cell(grid, step, pitch, playhead_step == Some(step)));
    }
    Line::from(spans)
}

fn cell(grid: &RollView, step: u32, pitch: u8, playhead: bool) -> Span<'static> {
    let from = i64::from(step) * step_ticks(grid);
    let to = from + step_ticks(grid);
    let note = grid
        .notes
        .iter()
        .find(|n| n.pitch == pitch && n.start < to && n.start + n.length > from);
    let cursor = step == cursor_cell(grid) && pitch == grid.cursor_pitch;
    let background = playhead.then_some(PLAYHEAD_BG);
    let with_bg = |style: Style| background.map_or(style, |bg| style.bg(bg));
    let (text, style) = match (note, cursor) {
        // The cursor on a note: brackets on the note's colour, so it reads as
        // both "cursor" and "note here".
        (Some(n), true) => (
            "[]",
            Style::new()
                .fg(Color::Black)
                .bg(velocity_color(n.velocity))
                .add_modifier(Modifier::BOLD),
        ),
        (None, true) => ("[]", CURSOR_EMPTY),
        (Some(n), false) => {
            let text = if n.start >= from {
                "\u{2588}\u{2588}"
            } else {
                "\u{2592}\u{2592}"
            };
            (text, with_bg(Style::new().fg(velocity_color(n.velocity))))
        }
        // Dots only on white-key rows, like the light rows of a piano roll.
        (None, false) => {
            let fg = if playhead {
                Color::Gray
            } else {
                Color::DarkGray
            };
            let text = if is_black_key(pitch) { "  " } else { "\u{b7} " };
            (text, with_bg(Style::new().fg(fg)))
        }
    };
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

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::{App, RollNote};

    fn view_with(notes: Vec<RollNote>) -> RollView {
        let mut g = App::new().view().roll;
        g.notes = notes;
        g.cursor_tick = 15 * 240;
        g.cursor_pitch = 0;
        g
    }

    fn note(start: i64, length: i64, pitch: u8, velocity: u8) -> RollNote {
        RollNote {
            start,
            length,
            pitch,
            velocity,
            cut_left: false,
            cut_right: false,
        }
    }

    const FULL: &str = "\u{2588}\u{2588}";
    const CONT: &str = "\u{2592}\u{2592}";
    const EMPTY: &str = "\u{b7} ";

    fn glyph(g: &RollView, step: u32, pitch: u8) -> String {
        cell(g, step, pitch, false).content.to_string()
    }

    #[test]
    fn a_note_fills_exactly_its_own_steps() {
        let g = view_with(vec![note(240, 240, 60, 100), note(480, 480, 62, 100)]);
        assert_eq!(glyph(&g, 0, 60), EMPTY, "starts on the next step");
        assert_eq!(glyph(&g, 1, 60), FULL);
        assert_eq!(glyph(&g, 2, 60), EMPTY, "ends exactly at the step boundary");
        assert_eq!(glyph(&g, 1, 62), EMPTY);
        assert_eq!(glyph(&g, 2, 62), FULL);
        assert_eq!(glyph(&g, 3, 62), CONT, "a long note continues");
        assert_eq!(glyph(&g, 4, 62), EMPTY);
    }

    /// A 16/4 bar (64 steps, 144 columns) cannot fit in 100 columns, so the
    /// window shows what fits and moves with the cursor.
    #[test]
    fn a_bar_wider_than_the_screen_still_shows_the_cursor() {
        let mut g = view_with(Vec::new());
        g.length = 64 * 240;
        g.bar_ticks = 64 * 240;
        for cursor in [0_u32, 30, 48, 63] {
            g.cursor_tick = i64::from(cursor) * 240;
            let steps = visible_steps(&g, 100);
            assert!(steps.contains(&cursor), "cursor {cursor} in {steps:?}");
            let cols = u32::from(CELL_WIDTH) * steps.len() as u32 + steps.len() as u32 / 4;
            assert!(
                cols <= u32::from(100 - KEY_WIDTH),
                "{steps:?} needs {cols} columns"
            );
        }
        // Too narrow for even one beat: single steps, never an empty page.
        g.cursor_tick = 5 * 240;
        let steps = visible_steps(&g, KEY_WIDTH + 4);
        assert!(steps.contains(&5), "{steps:?}");
    }

    #[test]
    fn black_keys_are_found_by_pitch_class() {
        let black: Vec<u8> = (60..72).filter(|p| is_black_key(*p)).collect();
        assert_eq!(black, [61, 63, 66, 68, 70]);
        let g = view_with(Vec::new());
        assert_eq!(cell(&g, 0, 70, false).content, "  ", "no dot on black keys");
        assert_eq!(cell(&g, 0, 69, false).content, EMPTY);
        assert_eq!(cell(&g, 0, 70, false).style.bg, None, "no fixed shading");
    }

    #[test]
    fn velocity_colours_change_at_48_and_96() {
        let colour = |v: u8| {
            let g = view_with(vec![note(0, 240, 60, v)]);
            cell(&g, 0, 60, false).style.fg
        };
        assert_eq!(colour(1), Some(Color::Blue));
        assert_eq!(colour(47), Some(Color::Blue));
        assert_eq!(colour(48), Some(Color::Cyan));
        assert_eq!(colour(95), Some(Color::Cyan));
        assert_eq!(colour(96), Some(Color::LightCyan));
        assert_eq!(colour(127), Some(Color::LightCyan));
    }

    fn ruler_text(g: &RollView, steps: std::ops::Range<u32>) -> Vec<String> {
        ruler(g, &steps)
            .spans
            .iter()
            .map(|s| s.content.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect()
    }

    #[test]
    fn the_ruler_numbers_bars_and_beats_from_one() {
        let g = view_with(Vec::new());
        assert_eq!(ruler_text(&g, 0..16), ["1", "2", "3", "4"]);
        assert_eq!(ruler_text(&g, 48..64), ["4", "2", "3", "4"]);
    }

    #[test]
    fn the_cursor_is_distinct_on_empty_cells_and_on_notes() {
        let mut g = view_with(vec![note(0, 240, 60, 100)]);
        g.cursor_pitch = 60;
        g.cursor_tick = 0;
        let on_note = cell(&g, 0, 60, false);
        assert_eq!(on_note.content, "[]");
        assert_eq!(
            on_note.style.bg,
            Some(Color::LightCyan),
            "drawn on the note colour"
        );
        g.cursor_tick = 240;
        let on_empty = cell(&g, 1, 60, false);
        assert_eq!(on_empty.content, "[]");
        assert!(on_empty.style.add_modifier.contains(Modifier::REVERSED));
        assert_eq!(on_empty.style.bg, None);
    }

    fn five_bars() -> RollView {
        let mut g = view_with(Vec::new());
        g.length = 80 * 240;
        g.cols = 200;
        g
    }

    #[test]
    fn the_window_starts_at_the_scroll_and_stops_at_the_pattern_end() {
        let mut g = five_bars();
        // 120 columns: (120 - 5) columns hold 51 steps with separators.
        g.cursor_tick = 0;
        assert_eq!(visible_steps(&g, 120), 0..51);
        g.scroll_tick = 48 * 240;
        g.cursor_tick = 64 * 240;
        assert_eq!(visible_steps(&g, 120), 48..80, "ends with the pattern");
        // Narrow: whole steps only, and the cursor is always inside.
        g.scroll_tick = 48 * 240;
        g.cursor_tick = 70 * 240;
        let steps = visible_steps(&g, 20);
        assert!(steps.contains(&70), "{steps:?}");
        assert!(steps.len() <= 6, "{steps:?}");
    }

    #[test]
    fn the_window_never_shows_more_than_the_view_model_sent() {
        let mut g = five_bars();
        g.cols = 20; // 2400 ticks: 10 steps
        g.cursor_tick = 0;
        assert_eq!(visible_steps(&g, 120), 0..10);
    }

    #[test]
    fn the_viewport_follows_the_body_size() {
        let body = Rect::new(0, 0, 120, 36);
        let v = viewport(body);
        assert_eq!(u16::from(v.roll_rows), 36 - 3);
        // 120 - 2 (border) - 5 (keys) = 113 columns; 8/9 of them.
        assert_eq!(v.roll_cols, 100);
        assert_eq!(viewport(Rect::new(0, 0, 10, 2)).roll_rows, 1);
    }
}
