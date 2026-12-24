//! Overlays: the patch picker, the help screen and the recovery question.

use app_core::{HelpGroup, HelpView, PickerView, RecoveryView};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// A rectangle of `width` x `height` (clamped to `area`) in the middle of `area`.
fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let [_, row, _] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(height.min(area.height)),
        Constraint::Fill(1),
    ])
    .areas(area);
    let [_, rect, _] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(width.min(area.width)),
        Constraint::Fill(1),
    ])
    .areas(row);
    rect
}

pub fn picker(frame: &mut Frame, area: Rect, picker: &PickerView) {
    let height = u16::try_from(picker.items.len())
        .unwrap_or(u16::MAX)
        .saturating_add(2);
    let rect = centered(area, 36, height);
    // Show the window of rows that keeps the selected one in view.
    let visible = usize::from(rect.height.saturating_sub(2)).max(1);
    let offset = picker.selected.saturating_sub(visible - 1);
    let lines: Vec<Line> = picker
        .items
        .iter()
        .enumerate()
        .skip(offset)
        .take(visible)
        .map(|(i, name)| {
            if i == picker.selected {
                Line::styled(
                    format!("> {name}"),
                    Style::new().add_modifier(Modifier::REVERSED),
                )
            } else {
                Line::from(format!("  {name}"))
            }
        })
        .collect();
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(lines)
            .block(Block::bordered().title(format!(" {}  enter:choose esc:cancel ", picker.title))),
        rect,
    );
}

/// The width of the recovery question.
const QUESTION_WIDTH: u16 = 72;

/// The question about unsaved changes, as tall as its wrapped lines need.
/// What does not fit on the screen is cut off above the keys.
pub fn recovery(frame: &mut Frame, area: Rect, question: &RecoveryView) {
    let width = QUESTION_WIDTH.min(area.width);
    // The borders and a blank cell at each side.
    let text_width = usize::from(width.saturating_sub(4)).max(1);
    let keys = wrap(question.keys, text_width);
    let mut body: Vec<String> = question
        .lines
        .iter()
        .flat_map(|line| wrap(line, text_width))
        .collect();
    let room = usize::from(area.height).saturating_sub(keys.len() + 2);
    cut_rows(&mut body, room, text_width);
    let lines: Vec<Line> = body
        .into_iter()
        .chain(keys)
        .map(|line| Line::from(format!(" {line}")))
        .collect();
    let height = u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .saturating_add(2);
    let rect = centered(area, width, height);
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(format!(" {} ", question.title))),
        rect,
    );
}

/// Keeps the first `room` rows; if any are left out, the last one kept ends in
/// an ellipsis.
fn cut_rows(rows: &mut Vec<String>, room: usize, width: usize) {
    if rows.len() <= room {
        return;
    }
    rows.truncate(room);
    if let Some(last) = rows.last_mut() {
        while last.width() >= width && last.pop().is_some() {}
        last.push(ELLIPSIS);
    }
}

/// `text` in lines of at most `width` columns, broken at spaces; a word longer
/// than a line, such as a path, is broken where the line ends.
pub(super) fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0;
    for c in text.chars() {
        let cells = c.width().unwrap_or(0);
        if used + cells > width && !line.is_empty() {
            // The word that does not fit moves down, unless it is the line.
            let at = if c == ' ' {
                line.len()
            } else {
                line.rfind(' ').filter(|&at| at > 0).unwrap_or(line.len())
            };
            let rest = line.split_off(at).trim_start().to_owned();
            lines.push(std::mem::replace(&mut line, rest));
            used = line.chars().filter_map(UnicodeWidthChar::width).sum();
        }
        if c != ' ' || !line.is_empty() {
            line.push(c);
            used += cells;
        }
    }
    lines.push(line);
    lines
}

/// The longest chord column of a help page of several columns.
const MAX_CHORD_WIDTH: usize = 14;
/// Blank cells at the right of each help column.
const GUTTER: u16 = 2;
/// Shown in place of a description that does not fit.
const ELLIPSIS: char = '\u{2026}';

/// The help overlay's rectangle on a terminal of `area`.
fn help_rect(area: Rect) -> Rect {
    centered(
        area,
        area.width.saturating_sub(8),
        area.height.saturating_sub(2),
    )
}

/// The rows of the help page a terminal of `area` shows.
pub fn help_rows(area: Rect) -> u16 {
    Block::bordered().inner(help_rect(area)).height
}

/// The help overlay: the open page's lines, flowing over its columns, from
/// the row it is scrolled to.
pub fn help(frame: &mut Frame, area: Rect, help: &HelpView) {
    let rect = help_rect(area);
    let block = Block::bordered().title(format!(" {} ", help.title()));
    let inner = block.inner(rect);
    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);

    let columns = u16::try_from(help.columns).unwrap_or(1).max(1);
    let slot = inner.width / columns;
    let lines = help_lines(help, usize::from(slot.saturating_sub(GUTTER)));
    let areas = Layout::horizontal(vec![
        Constraint::Ratio(1, u32::from(columns));
        usize::from(columns)
    ])
    .split(inner);
    // A page that fits fills one column after the other.
    let height = usize::from(inner.height);
    let column_length = help.total.max(height).max(1);
    for (column, area) in lines.chunks(column_length).zip(areas.iter()) {
        let shown: Vec<Line> = column
            .iter()
            .skip(help.first)
            .take(height)
            .cloned()
            .collect();
        frame.render_widget(Paragraph::new(shown), *area);
    }
}

/// `shift-left` as `S-\u{2190}` and `backspace` as `bksp`: the long names would
/// squeeze the descriptions of the whole group.
pub(super) fn short_chord(chord: &str) -> String {
    chord
        .replace("shift-left", "S-\u{2190}")
        .replace("shift-right", "S-\u{2192}")
        .replace("shift-up", "S-\u{2191}")
        .replace("shift-down", "S-\u{2193}")
        .replace("backspace", "bksp")
        .replace("delete", "del")
}

/// `text` cut to `width` chars; a cut one ends in an ellipsis, after the last
/// whole word that fits (a hard cut only when the first word alone is too long).
pub(super) fn fit(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let kept: String = text.chars().take(width.saturating_sub(1)).collect();
    let at_boundary = text
        .chars()
        .nth(kept.chars().count())
        .is_none_or(char::is_whitespace);
    let words = match kept.rfind(char::is_whitespace) {
        Some(end) if !at_boundary => kept[..end].trim_end(),
        _ => kept.trim_end(),
    };
    let cut = if words.is_empty() { &kept } else { words };
    format!("{cut}{ELLIPSIS}")
}

/// A group heading and its rows in a column `column.width` cells wide.
fn group_lines(group: &HelpGroup, column: Column) -> Vec<Line<'static>> {
    let chords: Vec<String> = group
        .entries
        .iter()
        .map(|e| short_chord(&e.chords))
        .collect();
    let chord_width = chords
        .iter()
        .map(|chord| chord.chars().count())
        .max()
        .unwrap_or(0)
        .min(column.max_chord);
    // One leading space and one between the columns.
    let description_width = column.width.saturating_sub(chord_width + 2);
    let heading = Line::styled(
        group.title(),
        Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
    );
    let body = chords.iter().zip(&group.entries).map(|(chord, entry)| {
        let chord = fit(chord, column.max_chord);
        Line::from(vec![
            Span::styled(
                format!(" {chord:<chord_width$}"),
                Style::new().fg(Color::Cyan),
            ),
            Span::raw(format!(" {}", fit(entry.description, description_width))),
        ])
    });
    std::iter::once(heading).chain(body).collect()
}

/// The widths of a help column.
#[derive(Clone, Copy)]
struct Column {
    width: usize,
    max_chord: usize,
}

/// The lines of the open page: a heading per group, then its entries. A page
/// of one column has room for every chord.
pub(super) fn help_lines(help: &HelpView, column_width: usize) -> Vec<Line<'static>> {
    let column = Column {
        width: column_width,
        max_chord: if help.columns == 1 {
            column_width
        } else {
            MAX_CHORD_WIDTH
        },
    };
    help.groups
        .iter()
        .flat_map(|group| group_lines(group, column))
        .collect()
}
