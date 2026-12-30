//! The bar and beat numbers over the time columns of a screen.

use app_core::{CellRect, RulerKind, RulerMark};

use super::{pen::Pen, theme};

/// The numbers in `row`; one that would touch the number before it is left
/// out, beats before bars.
pub(super) fn draw(pen: &Pen, row: CellRect, marks: &[RulerMark]) {
    let mut taken: Vec<(u16, u16)> = Vec::new();
    for (kind, colour) in [
        (RulerKind::Bar, theme::BRIGHT),
        (RulerKind::Beat, theme::DIM),
    ] {
        for mark in marks.iter().filter(|m| m.kind == kind) {
            let width = u16::try_from(mark.label.chars().count()).unwrap_or(u16::MAX);
            let (from, to) = (mark.col, mark.col.saturating_add(width));
            let touches = taken.iter().any(|(a, b)| from <= *b && *a <= to);
            if touches || to > row.w {
                continue;
            }
            taken.push((from, to));
            let cells = CellRect::new(row.x + mark.col, row.y, width, 1);
            pen.line(cells, &mark.label, colour);
        }
    }
}
