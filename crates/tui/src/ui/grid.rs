//! The Pattern screen: a step grid with a piano-key column, one row per
//! semitone (highest at the top) and one two-cell column per step.

use app_core::{GridView, ViewSnapshot, note_name};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

/// Width of the piano-key column ("C#-1 ").
const KEY_WIDTH: u16 = 5;
/// Cells per step.
const CELL_WIDTH: u16 = 2;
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

pub fn draw(frame: &mut Frame, area: Rect, view: &ViewSnapshot) {
    let grid = &view.grid;
    let Some(name) = &grid.pattern_name else {
        frame.render_widget(
            Paragraph::new("This song has no pattern.").block(Block::bordered().title("Pattern")),
            area,
        );
        return;
    };
    let title = format!(" {name}  {} steps, {} ticks ", grid.steps, grid.length);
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

/// The steps of the page that holds the cursor. The view jumps by a page
/// instead of creeping.
fn visible_steps(grid: &GridView, width: u16) -> std::ops::Range<u32> {
    let page = page_steps(grid, u32::from(width.saturating_sub(KEY_WIDTH)));
    let first = grid.cursor_step / page * page;
    first..grid.steps.min(first + page)
}

/// Steps per page in `avail` columns: as many whole bars as fit, else whole
/// beats (a wide bar, such as 16/4), else single steps. Always at least one.
fn page_steps(grid: &GridView, avail: u32) -> u32 {
    let per_bar = grid.steps_per_bar.max(1);
    let per_beat = grid.steps_per_beat.max(1);
    // Every bar or beat starts with a one-column separator.
    let cols = |steps: u32, separators: u32| u32::from(CELL_WIDTH) * steps + separators;
    let bar_cols = cols(per_bar, per_bar.div_ceil(per_beat));
    if bar_cols <= avail {
        return avail / bar_cols * per_bar;
    }
    let beat_cols = cols(per_beat, 1);
    if beat_cols <= avail {
        return avail / beat_cols * per_beat;
    }
    (avail / cols(1, 1)).max(1)
}

const fn is_black_key(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

fn separator(grid: &GridView, step: u32) -> Option<Span<'static>> {
    if step.is_multiple_of(grid.steps_per_bar.max(1)) {
        Some(Span::styled("\u{2503}", Style::new().fg(Color::Gray)))
    } else if step.is_multiple_of(grid.steps_per_beat.max(1)) {
        Some(Span::styled("\u{2502}", Style::new().fg(Color::DarkGray)))
    } else {
        None
    }
}

/// Bar numbers at bar starts, beat numbers at the other beats.
fn ruler(grid: &GridView, steps: &std::ops::Range<u32>) -> Line<'static> {
    let mut spans = vec![Span::raw(" ".repeat(usize::from(KEY_WIDTH)))];
    for step in steps.clone() {
        if separator(grid, step).is_some() {
            spans.push(Span::raw(" "));
        }
        let per_bar = grid.steps_per_bar.max(1);
        let per_beat = grid.steps_per_beat.max(1);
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

fn row(grid: &GridView, steps: &std::ops::Range<u32>, pitch: u8) -> Line<'static> {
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
        .map(|t| u32::try_from(t.max(0) / grid.step_ticks.max(1)).unwrap_or(u32::MAX));
    for step in steps.clone() {
        spans.extend(separator(grid, step));
        spans.push(cell(grid, step, pitch, playhead_step == Some(step)));
    }
    Line::from(spans)
}

fn cell(grid: &GridView, step: u32, pitch: u8, playhead: bool) -> Span<'static> {
    let from = i64::from(step) * grid.step_ticks;
    let to = from + grid.step_ticks;
    let note = grid
        .notes
        .iter()
        .find(|n| n.pitch == pitch && n.start < to && n.start + n.length > from);
    let cursor = step == grid.cursor_step && pitch == grid.cursor_pitch;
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
    use app_core::{App, GridNote};

    fn view_with(notes: Vec<GridNote>) -> GridView {
        let mut g = App::new().view().grid;
        g.notes = notes;
        g.cursor_step = 15;
        g.cursor_pitch = 0;
        g
    }

    fn note(start: i64, length: i64, pitch: u8, velocity: u8) -> GridNote {
        GridNote {
            start,
            length,
            pitch,
            velocity,
        }
    }

    const FULL: &str = "\u{2588}\u{2588}";
    const CONT: &str = "\u{2592}\u{2592}";
    const EMPTY: &str = "\u{b7} ";

    fn glyph(g: &GridView, step: u32, pitch: u8) -> String {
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
    /// view pages by beats and the cursor stays on screen.
    #[test]
    fn a_bar_wider_than_the_screen_pages_by_beats() {
        let mut g = view_with(Vec::new());
        g.steps = 64;
        g.steps_per_bar = 64;
        g.steps_per_beat = 4;
        for cursor in [0, 30, 48, 63] {
            g.cursor_step = cursor;
            let steps = visible_steps(&g, 100);
            assert!(steps.contains(&cursor), "cursor {cursor} in {steps:?}");
            let cols = u32::from(CELL_WIDTH) * steps.len() as u32 + steps.len() as u32 / 4;
            assert!(
                cols <= u32::from(100 - KEY_WIDTH),
                "{steps:?} needs {cols} columns"
            );
            assert_eq!(steps.start % 4, 0, "pages start on a beat");
        }
        // Too narrow for even one beat: single steps, never an empty page.
        g.cursor_step = 5;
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

    fn ruler_text(g: &GridView, steps: std::ops::Range<u32>) -> Vec<String> {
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
    fn the_grid_uses_only_named_colours_and_attributes() {
        let mut g = view_with(vec![note(0, 480, 60, 100)]);
        g.cursor_pitch = 60;
        let styles = [
            cell(&g, 0, 60, true).style,  // note start under the playhead
            cell(&g, 1, 60, false).style, // sustain
            cell(&g, 2, 60, false).style, // empty
            cell(&g, 2, 61, true).style,  // empty black key, playhead
        ];
        for s in styles {
            for c in [s.fg, s.bg].into_iter().flatten() {
                assert!(
                    !matches!(c, Color::Indexed(_) | Color::Rgb(..)),
                    "theme-dependent colour {c:?} in {s:?}"
                );
            }
        }
    }

    #[test]
    fn the_cursor_is_distinct_on_empty_cells_and_on_notes() {
        let mut g = view_with(vec![note(0, 240, 60, 100)]);
        g.cursor_pitch = 60;
        g.cursor_step = 0;
        let on_note = cell(&g, 0, 60, false);
        assert_eq!(on_note.content, "[]");
        assert_eq!(
            on_note.style.bg,
            Some(Color::LightCyan),
            "drawn on the note colour"
        );
        g.cursor_step = 1;
        let on_empty = cell(&g, 1, 60, false);
        assert_eq!(on_empty.content, "[]");
        assert!(on_empty.style.add_modifier.contains(Modifier::REVERSED));
        assert_eq!(on_empty.style.bg, None);
    }

    fn five_bars() -> GridView {
        let mut g = view_with(Vec::new());
        g.steps = 80;
        g
    }

    #[test]
    fn pages_hold_whole_bars_and_the_cursor_page_is_shown() {
        let mut g = five_bars();
        // 120 columns: (120 - 5) / 36 = 3 bars fit.
        g.cursor_step = 0;
        assert_eq!(visible_steps(&g, 120), 0..48);
        g.cursor_step = 47;
        assert_eq!(visible_steps(&g, 120), 0..48);
        g.cursor_step = 64; // bar 5 is on the second page
        assert_eq!(visible_steps(&g, 120), 48..80);
        // Too narrow for one bar (15 columns): pages of whole beats instead,
        // so the cursor stays visible.
        g.cursor_step = 50;
        assert_eq!(visible_steps(&g, 20), 48..52);
        // Exactly two bars fit.
        g.cursor_step = 48;
        assert_eq!(visible_steps(&g, 5 + 72), 32..64);
    }
}
