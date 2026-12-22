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
/// The terminal width from which the help overlay uses three columns.
const WIDE_HELP: u16 = 100;

/// The help overlay: the bindings of each scope and mode, flowing over two
/// columns, or three from 100 terminal columns.
pub fn help(frame: &mut Frame, area: Rect, groups: &[HelpGroup]) {
    let rect = centered(
        area,
        area.width.saturating_sub(8),
        area.height.saturating_sub(4),
    );
    let block = Block::bordered().title(" Help  esc:close ");
    let inner = block.inner(rect);
    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);

    let columns: u16 = if area.width >= WIDE_HELP { 3 } else { 2 };
    let lines = help_lines(groups, usize::from(inner.width / columns));
    let height = usize::from(inner.height).max(1);
    let areas = Layout::horizontal(vec![
        Constraint::Ratio(1, u32::from(columns));
        usize::from(columns)
    ])
    .split(inner);
    for (column, area) in lines
        .chunks(height)
        .take(usize::from(columns))
        .zip(areas.iter())
    {
        frame.render_widget(Paragraph::new(column.to_vec()), *area);
    }
}

/// `shift-left` as `S-\u{2190}`: the long names of the shifted arrows would not fit.
fn short_chord(chord: &str) -> String {
    chord
        .replace("shift-left", "S-\u{2190}")
        .replace("shift-right", "S-\u{2192}")
        .replace("shift-up", "S-\u{2191}")
        .replace("shift-down", "S-\u{2193}")
}

pub(super) fn help_lines(groups: &[HelpGroup], column_width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for group in groups {
        lines.push(Line::styled(
            group.title(),
            Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
        ));
        let chords: Vec<String> = group
            .entries
            .iter()
            .map(|e| short_chord(&e.chords))
            .collect();
        let chord_width = chords
            .iter()
            .map(|c| c.chars().count())
            .max()
            .unwrap_or(0)
            .min(MAX_CHORD_WIDTH);
        let description_width = column_width.saturating_sub(chord_width + 2);
        for (e, chord) in group.entries.iter().zip(chords) {
            let chord: String = chord.chars().take(MAX_CHORD_WIDTH).collect();
            let description: String = e.description.chars().take(description_width).collect();
            lines.push(Line::from(vec![
                Span::styled(
                    format!(" {chord:<chord_width$}"),
                    Style::new().fg(Color::Cyan),
                ),
                Span::raw(format!(" {description}")),
            ]));
        }
    }
    lines.extend(mouse_help_lines(column_width));
    lines
}

/// The `Mouse` group: static rows from app-core, after the keymap groups.
fn mouse_help_lines(column_width: usize) -> Vec<Line<'static>> {
    let chord_width = MOUSE_HELP
        .iter()
        .map(|(gesture, _)| gesture.chars().count())
        .max()
        .unwrap_or(0)
        .min(MAX_CHORD_WIDTH);
    let description_width = column_width.saturating_sub(chord_width + 2);
    let title = Line::styled(
        "mouse",
        Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
    );
    let rows = MOUSE_HELP.iter().map(|(gesture, effect)| {
        let gesture: String = gesture.chars().take(MAX_CHORD_WIDTH).collect();
        let effect: String = effect.chars().take(description_width).collect();
        Line::from(vec![
            Span::styled(
                format!(" {gesture:<chord_width$}"),
                Style::new().fg(Color::Cyan),
            ),
            Span::raw(format!(" {effect}")),
        ])
    });
    std::iter::once(title).chain(rows).collect()
}
