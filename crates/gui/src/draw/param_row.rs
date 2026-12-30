//! One line of a parameter list: the name, the value and its bar, in the
//! columns where app-core hit-tests them.

use app_core::{BAR_CELLS, CellRect, LABEL_CHARS, ParamRowView, VALUE_CHARS};
use eframe::egui::{Color32, Stroke};

use super::{pen::Pen, theme};

const VALUE_COL: u16 = LABEL_CHARS as u16 + 1;
const BAR_COL: u16 = VALUE_COL + VALUE_CHARS as u16 + 1;
/// What follows the bar: the `A` of an automated parameter, or the `x` that
/// removes an effect.
const TAIL_COL: u16 = BAR_COL + BAR_CELLS as u16 + 1;

/// What the name and the value columns say, and in which colour.
pub(super) struct Texts<'a> {
    pub label: &'a str,
    pub value: &'a str,
    pub colour: Color32,
}

/// `width` cells from column `col` of the row `cells`.
fn at(cells: CellRect, col: u16, width: usize) -> CellRect {
    let width = u16::try_from(width).unwrap_or(u16::MAX);
    let room = cells.w.saturating_sub(col);
    CellRect::new(cells.x + col, cells.y, width.min(room), 1)
}

/// The heading of a section, with a rule to the end of the row.
pub(super) fn header(pen: &Pen, cells: CellRect, label: &str) {
    let rect = pen.grid().rect(cells);
    let end = pen.text(rect, rect.left(), (label, theme::CYAN));
    let rule = end + pen.grid().cell.x..=rect.right();
    if !rule.is_empty() {
        let line = Stroke::new(1.0, theme::GRID_LINE);
        pen.painter().hline(rule, rect.center().y, line);
    }
}

/// The name, and the value right-aligned in its column.
pub(super) fn texts(pen: &Pen, cells: CellRect, texts: &Texts) {
    pen.line(at(cells, 0, LABEL_CHARS), texts.label, texts.colour);
    let value = format!("{:>VALUE_CHARS$.VALUE_CHARS$}", texts.value);
    pen.line(at(cells, VALUE_COL, VALUE_CHARS), &value, texts.colour);
}

pub(super) fn bar(pen: &Pen, cells: CellRect, fill: f32) {
    pen.bar(at(cells, BAR_COL, BAR_CELLS), fill);
}

/// The character after the bar.
pub(super) fn tail(pen: &Pen, cells: CellRect, text: &str, colour: Color32) {
    pen.line(at(cells, TAIL_COL, 1), text, colour);
}

/// A parameter, or the heading of a section of them.
pub(super) fn draw(pen: &Pen, cells: CellRect, row: &ParamRowView, selected: bool) {
    if row.header {
        header(pen, cells, &row.label);
        return;
    }
    if selected {
        pen.fill(cells, theme::TAB);
    }
    let colour = if selected || !row.is_default {
        theme::BRIGHT
    } else {
        theme::TEXT
    };
    let columns = Texts {
        label: &row.label,
        value: &row.value_text,
        colour,
    };
    texts(pen, cells, &columns);
    bar(pen, cells, row.fill);
    if let Some(mark) = row.mark {
        tail(pen, cells, "A", theme::mark(mark));
    }
}
