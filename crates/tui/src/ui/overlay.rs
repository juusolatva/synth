//! Overlays: the patch picker and the help screen.

use app_core::{HelpGroup, MOUSE_HELP, PickerView};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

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

/// The longest chord column of the help overlay.
const MAX_CHORD_WIDTH: usize = 14;
/// The help overlay always flows over three columns (the layout needs 100
/// terminal columns, see `MIN_WIDTH`).
const HELP_COLUMNS: u16 = 3;
/// Blank cells at the right of each help column.
const GUTTER: u16 = 2;
/// Shown in place of a description that does not fit.
const ELLIPSIS: char = '\u{2026}';

/// The help overlay: the bindings of each scope and mode, flowing over three
/// columns. What does not fit ends in a `+N more` line.
pub fn help(frame: &mut Frame, area: Rect, groups: &[HelpGroup]) {
    let rect = centered(
        area,
        area.width.saturating_sub(8),
        area.height.saturating_sub(2),
    );
    let block = Block::bordered().title(" Help  esc:close ");
    let inner = block.inner(rect);
    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);

    let slot = inner.width / HELP_COLUMNS;
    let lines = help_lines(groups, usize::from(slot.saturating_sub(GUTTER)));
    let areas = Layout::horizontal(vec![
        Constraint::Ratio(1, u32::from(HELP_COLUMNS));
        usize::from(HELP_COLUMNS)
    ])
    .split(inner);
    let columns = flow_columns(lines, usize::from(inner.height).max(1));
    for (column, area) in columns.into_iter().zip(areas.iter()) {
        frame.render_widget(Paragraph::new(column), *area);
    }
}

/// Splits `lines` into at most [`HELP_COLUMNS`] columns of `height` lines. When
/// they do not all fit, the last line shown says how many were left out.
pub(super) fn flow_columns(
    mut lines: Vec<Line<'static>>,
    height: usize,
) -> Vec<Vec<Line<'static>>> {
    let capacity = height * usize::from(HELP_COLUMNS);
    if lines.len() > capacity {
        let kept = capacity.saturating_sub(1);
        let hidden = lines.len() - kept;
        lines.truncate(kept);
        lines.push(Line::styled(
            format!(" +{hidden} more"),
            Style::new().fg(Color::DarkGray),
        ));
    }
    lines.chunks(height).map(<[_]>::to_vec).collect()
}

/// `shift-left` as `S-\u{2190}` and `backspace` as `bksp`: the long names would
/// squeeze the descriptions of the whole group.
fn short_chord(chord: &str) -> String {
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

/// A group heading and its `(chord, description)` rows in a column
/// `column_width` cells wide.
fn group_lines(
    title: String,
    rows: &[(String, String)],
    column_width: usize,
) -> Vec<Line<'static>> {
    let chord_width = rows
        .iter()
        .map(|(chord, _)| chord.chars().count())
        .max()
        .unwrap_or(0)
        .min(MAX_CHORD_WIDTH);
    // One leading space and one between the columns.
    let description_width = column_width.saturating_sub(chord_width + 2);
    let heading = Line::styled(
        title,
        Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
    );
    let body = rows.iter().map(|(chord, description)| {
        let chord = fit(chord, MAX_CHORD_WIDTH);
        Line::from(vec![
            Span::styled(
                format!(" {chord:<chord_width$}"),
                Style::new().fg(Color::Cyan),
            ),
            Span::raw(format!(" {}", fit(description, description_width))),
        ])
    });
    std::iter::once(heading).chain(body).collect()
}

pub(super) fn help_lines(groups: &[HelpGroup], column_width: usize) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = groups
        .iter()
        .flat_map(|group| {
            let rows: Vec<(String, String)> = group
                .entries
                .iter()
                .map(|e| (short_chord(&e.chords), e.description.to_owned()))
                .collect();
            group_lines(group.title(), &rows, column_width)
        })
        .collect();
    let mouse: Vec<(String, String)> = MOUSE_HELP
        .iter()
        .map(|(gesture, effect)| ((*gesture).to_owned(), (*effect).to_owned()))
        .collect();
    lines.extend(group_lines("mouse".to_owned(), &mouse, column_width));
    lines
}
