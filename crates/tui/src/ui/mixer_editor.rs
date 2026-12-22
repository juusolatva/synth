//! The insert editor: a bordered panel right of the master, listing the
//! parameters of the insert being edited in the Instrument screen's style.

use app_core::{EDITOR_WIDTH, InsertEditorView, MixerView};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};

use super::instrument::{row_line, scroll_offset};

/// Cells the panel takes from the strips, borders included.
pub(super) const PANEL_WIDTH: u16 = EDITOR_WIDTH;

/// The panel's rectangle inside `area` (the screen's block), when the
/// editor is open and fits.
fn panel_rect(area: Rect, mixer: &MixerView) -> Option<Rect> {
    let x = area.x + mixer.layout.origin.0 + mixer.layout.editor_x?;
    let right = area.x + area.width.saturating_sub(1);
    (x < right).then(|| Rect {
        x,
        y: area.y + 1,
        width: mixer.layout.editor_width.min(right - x),
        // Stops above the detail line, which stays readable in full.
        height: mixer.layout.rows.meter_top + mixer.layout.rows.meter_rows,
    })
}

pub(super) fn draw(frame: &mut Frame, area: Rect, mixer: &MixerView) {
    let (Some(editor), Some(rect)) = (&mixer.editor, panel_rect(area, mixer)) else {
        return;
    };
    let flag = if editor.bypassed { "  [bypassed]" } else { "" };
    let block = Block::bordered().title(format!(" {}{flag} ", editor.title));
    let inner = block.inner(rect);
    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);
    let lines = editor_lines(editor, usize::from(inner.height));
    frame.render_widget(Paragraph::new(lines), inner);
}

/// The key line, the visible parameter rows, and the typed value on the
/// last line while one is being entered.
fn editor_lines(editor: &InsertEditorView, height: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if let Some(key) = &editor.key {
        lines.push(Line::styled(
            format!("key: {key}"),
            Style::new().fg(Color::Cyan),
        ));
    }
    let reserved = usize::from(editor.entry.is_some());
    let room = height.saturating_sub(lines.len() + reserved);
    let first = scroll_offset(editor.rows.len(), editor.selected, room);
    lines.extend(
        editor
            .rows
            .iter()
            .enumerate()
            .skip(first)
            .take(room)
            .map(|(i, row)| row_line(row, i == editor.selected)),
    );
    if let Some(entry) = &editor.entry {
        lines.resize(height.saturating_sub(1), Line::default());
        lines.push(Line::styled(
            format!("{entry}_"),
            Style::new().add_modifier(Modifier::BOLD),
        ));
    }
    lines
}
