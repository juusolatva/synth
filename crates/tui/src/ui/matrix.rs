//! The Instrument screen's Mod page: the table of the mod slots, the sentence
//! about the selected one and the fixed routings.

use app_core::{
    AMOUNT_CHARS, CellRect, InstrumentView, MatrixGeom, MatrixView, ModCell, ModField, page_title,
};
use ratatui::Frame;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph, Wrap};

use super::instrument::{AUTO_MARK, bar, mark_style};
use super::rect_of;

pub fn draw(frame: &mut Frame, geom: MatrixGeom, inst: &InstrumentView, page: &MatrixView) {
    let block = Block::bordered().title(page_title(inst));
    frame.render_widget(block, rect_of(geom.panel()));
    draw_head(frame, geom);
    for slot in 0..u8::try_from(page.slots.len()).unwrap_or(0) {
        draw_slot(frame, geom, page, slot);
    }
    frame.render_widget(
        Paragraph::new(page.sentence.as_str()).wrap(Wrap { trim: true }),
        rect_of(geom.sentence()),
    );
    if let Some(reason) = &page.reason {
        put(frame, geom.reason(), reason, Style::new().fg(Color::Yellow));
    }
    draw_always_on(frame, geom, page);
}

fn put(frame: &mut Frame, area: CellRect, text: &str, style: Style) {
    frame.render_widget(Line::styled(text, style), rect_of(area));
}

fn heading() -> Style {
    Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD)
}

fn draw_head(frame: &mut Frame, geom: MatrixGeom) {
    put(frame, geom.number_head(), "#", heading());
    let names = ["From", "To", "Amount", "Scaled by"];
    for (field, name) in ModField::ALL.into_iter().zip(names) {
        put(frame, geom.head(field), name, heading());
    }
}

fn draw_slot(frame: &mut Frame, geom: MatrixGeom, page: &MatrixView, slot: u8) {
    let view = &page.slots[usize::from(slot)];
    let number = (slot + 1).to_string();
    put(frame, geom.number(slot), &number, Style::new());
    for (i, field) in ModField::ALL.into_iter().enumerate() {
        let cell = ModCell { slot, field };
        let area = geom.cell(cell);
        let value = &view.cells[i];
        let text = if field == ModField::Amount {
            format!("{value:>AMOUNT_CHARS$} {}", bar(view.fill))
        } else {
            // Padded, so that the whole cell shows the selection.
            format!("{value:<width$}", width = usize::from(area.w))
        };
        let style = if cell == page.selected {
            Style::new().add_modifier(Modifier::REVERSED)
        } else if view.changed[i] {
            Style::new().add_modifier(Modifier::BOLD)
        } else {
            Style::new()
        };
        put(frame, area, &text, style);
    }
    if let Some(mark) = view.mark {
        put(frame, geom.mark(slot), AUTO_MARK, mark_style(mark));
    }
}

fn draw_always_on(frame: &mut Frame, geom: MatrixGeom, page: &MatrixView) {
    let Some(routings) = &page.always_on else {
        return;
    };
    let title = Line::styled("Always on (section MOD of the Sound page)", heading());
    let none = routings.is_empty().then(|| Line::from("nothing"));
    let lines = routings.iter().map(|l| Line::from(l.as_str()));
    let lines: Vec<Line> = std::iter::once(title).chain(none).chain(lines).collect();
    frame.render_widget(Paragraph::new(lines), rect_of(geom.always_on()));
}
