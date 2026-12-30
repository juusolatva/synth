//! The Instrument screen's Mod page: the table of the mod slots, the sentence
//! about the selected one and the fixed routings.

use app_core::{AMOUNT_CHARS, CellPos, CellRect, MatrixGeom, MatrixView, ModCell, ModField};

use super::{pen::Pen, theme};

pub(super) fn draw(pen: &Pen, geom: &MatrixGeom, page: &MatrixView) {
    pen.line(geom.number_head(), "#", theme::CYAN);
    let names = ["From", "To", "Amount", "Scaled by"];
    for (field, name) in ModField::ALL.into_iter().zip(names) {
        pen.line(geom.head(field), name, theme::CYAN);
    }
    for slot in 0..u8::try_from(page.slots.len()).unwrap_or(0) {
        draw_slot(pen, geom, page, slot);
    }
    let sentence = geom.sentence();
    if sentence.h > 0 {
        let at = CellPos::new(sentence.x, sentence.y);
        pen.paragraph(at, sentence.w, &page.sentence);
    }
    if let Some(reason) = &page.reason {
        pen.line(geom.reason(), reason, theme::YELLOW);
    }
    if let Some(routings) = &page.always_on {
        draw_always_on(pen, geom.always_on(), routings);
    }
}

fn draw_slot(pen: &Pen, geom: &MatrixGeom, page: &MatrixView, slot: u8) {
    let view = &page.slots[usize::from(slot)];
    pen.line(geom.number(slot), &(slot + 1).to_string(), theme::DIM);
    for (i, field) in ModField::ALL.into_iter().enumerate() {
        let cell = ModCell { slot, field };
        let cells = geom.cell(cell);
        let selected = cell == page.selected;
        if selected {
            pen.fill(cells, theme::TAB);
        }
        let colour = if selected || view.changed[i] {
            theme::BRIGHT
        } else {
            theme::TEXT
        };
        let value = &view.cells[i];
        if field == ModField::Amount {
            pen.line(cells, &format!("{value:>AMOUNT_CHARS$}"), colour);
        } else {
            pen.line(cells, value, colour);
        }
    }
    pen.bar(geom.bar(slot), view.fill);
    if let Some(mark) = view.mark {
        pen.line(geom.mark(slot), "A", theme::mark(mark));
    }
}

/// The routings that are on whatever the slots say, below a heading.
fn draw_always_on(pen: &Pen, area: CellRect, routings: &[String]) {
    let title = ("Always on (section MOD of the Sound page)", theme::CYAN);
    let none = routings.is_empty().then_some(("nothing", theme::TEXT));
    let routings = routings.iter().map(|r| (r.as_str(), theme::TEXT));
    let lines = std::iter::once(title).chain(none).chain(routings);
    for (y, (text, colour)) in (area.y..area.y + area.h).zip(lines) {
        pen.line(CellRect::new(area.x, y, area.w, 1), text, colour);
    }
}
