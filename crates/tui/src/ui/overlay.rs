//! Overlays: the pickers, the help screen and the questions.

use super::{cell_rect, rect_of};
use app_core::{HELP_GUTTER, HelpEntry, HelpGroup, HelpView, PickerView, QuestionView};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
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
    let geom = picker.geom(cell_rect(area));
    let rect = rect_of(geom.rect);
    let width = usize::from(geom.rect.inner().w);
    let lines: Vec<Line> = geom
        .shown()
        .filter_map(|i| {
            let detail = picker.details.get(i).map_or("", String::as_str);
            let selected = i == picker.selected;
            Some(picker_row(picker.items.get(i)?, detail, selected, width))
        })
        .collect();
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(lines)
            .block(Block::bordered().title(format!(" {}  enter:choose esc:cancel ", picker.title))),
        rect,
    );
}

/// One item: its name, cut if it has to be, and at the right its detail.
fn picker_row(name: &str, detail: &str, selected: bool, width: usize) -> Line<'static> {
    let mark = if selected { "> " } else { "  " };
    if detail.is_empty() {
        let line = Line::from(format!("{mark}{name}"));
        return if selected { line.reversed() } else { line };
    }
    let room = width.saturating_sub(mark.width() + detail.width() + 3);
    let name = cut_to(name, room);
    let gap = " ".repeat(room.saturating_sub(name.width()) + 2);
    let line = Line::from(vec![
        Span::raw(format!("{mark}{name}{gap}")),
        Span::styled(format!("{detail} "), Style::new().fg(Color::DarkGray)),
    ]);
    if selected { line.reversed() } else { line }
}

/// `text` in at most `width` columns, with an ellipsis for what is cut off.
fn cut_to(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    let mut kept = String::new();
    for c in text.chars() {
        if kept.width() + c.width().unwrap_or(0) + 1 > width {
            break;
        }
        kept.push(c);
    }
    kept.push(ELLIPSIS);
    kept
}

/// The width of a question.
const QUESTION_WIDTH: u16 = 72;

/// A question, as tall as its wrapped lines need.
/// What does not fit on the screen is cut off above the keys.
pub fn question(frame: &mut Frame, area: Rect, question: &QuestionView) {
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

/// The longest chord column of a help page that has to cut its lines.
const MAX_CHORD_WIDTH: usize = 14;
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

/// Where a terminal of `area` shows the help page: inside the overlay's border.
pub fn help_page(area: Rect) -> Rect {
    Block::bordered().inner(help_rect(area))
}

/// The help overlay: the open page's lines, shared out over its columns, from
/// the row it is scrolled to.
pub fn help(frame: &mut Frame, area: Rect, help: &HelpView) {
    let rect = help_rect(area);
    let block = Block::bordered().title(format!(" {} ", help.title()));
    let inner = block.inner(rect);
    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);

    let areas = Layout::horizontal(help.columns.iter().map(|_| Constraint::Fill(1))).split(inner);
    let slot = areas.iter().map(|area| area.width).min().unwrap_or(0);
    let mut lines = help_lines(help, usize::from(slot.saturating_sub(HELP_GUTTER))).into_iter();
    for (&count, &area) in help.columns.iter().zip(areas.iter()) {
        let column: Vec<Line> = lines.by_ref().take(count).collect();
        let shown: Vec<Line> = column
            .into_iter()
            .skip(help.first)
            .take(usize::from(inner.height))
            .collect();
        frame.render_widget(Paragraph::new(shown), area);
    }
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
    let chords: Vec<String> = group.entries.iter().map(HelpEntry::short_chords).collect();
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

/// The lines of the open page: a heading per group, then its entries. The
/// chords give way to the descriptions only on a page that has to cut lines.
pub(super) fn help_lines(help: &HelpView, column_width: usize) -> Vec<Line<'static>> {
    let uncut = help.columns.len() == 1 || help.groups.iter().all(|g| g.width() <= column_width);
    let column = Column {
        width: column_width,
        max_chord: if uncut { column_width } else { MAX_CHORD_WIDTH },
    };
    help.groups
        .iter()
        .flat_map(|group| group_lines(group, column))
        .collect()
}
