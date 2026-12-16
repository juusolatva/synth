//! Overlays: the patch picker and the help screen.

use app_core::{HelpGroup, PickerView};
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
    let lines: Vec<Line> = picker
        .items
        .iter()
        .enumerate()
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
        Paragraph::new(lines).block(Block::bordered().title(" Patch  enter:choose esc:cancel ")),
        rect,
    );
}

/// The help overlay: the bindings of each scope, flowing over two columns.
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

    let lines = help_lines(groups);
    let height = usize::from(inner.height).max(1);
    let [left, right] = Layout::horizontal([Constraint::Percentage(50); 2]).areas(inner);
    for (column, area) in lines.chunks(height).take(2).zip([left, right]) {
        frame.render_widget(Paragraph::new(column.to_vec()), area);
    }
}

fn help_lines(groups: &[HelpGroup]) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for group in groups {
        lines.push(Line::styled(
            group.scope.name().to_owned(),
            Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
        ));
        for e in &group.entries {
            lines.push(Line::from(vec![
                Span::styled(format!(" {:<14}", e.chords), Style::new().fg(Color::Cyan)),
                Span::raw(e.description),
            ]));
        }
    }
    lines
}
