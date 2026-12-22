//! The Instrument screen's geometry (PLAN.md 6.4, 6.7): the one-line header,
//! the parameter list on the left and the plots on the right, and where a
//! row's value bar lies. The frontend draws from it and the pointer hit-test
//! inverts it, so the two cannot drift.

use crate::geom::CellRect;

/// Width of the list column, borders included.
pub const LIST_WIDTH: u16 = 46;
/// Cells of a value bar.
pub const BAR_CELLS: usize = 8;
/// Characters of the parameter name column.
pub const LABEL_CHARS: usize = 20;
/// Characters of the value column.
pub const VALUE_CHARS: usize = 10;
/// Offset of the value bar in a list row: the label, a space, the value and
/// a space.
const BAR_X: u16 = (LABEL_CHARS + 1 + VALUE_CHARS + 1) as u16;
/// The bar's last cell (cells count from 0).
pub const LAST_BAR_CELL: u8 = (BAR_CELLS - 1) as u8;

/// The first visible list row so that `selected` is in view, centred when it
/// can be.
#[must_use]
pub fn scroll_offset(total: usize, selected: usize, height: usize) -> usize {
    let max = total.saturating_sub(height);
    selected.saturating_sub(height / 2).min(max)
}

/// The Instrument body's rectangles. `body` is the screen's area: a header
/// line, then the list and the plots side by side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstGeom {
    body: CellRect,
}

impl InstGeom {
    #[must_use]
    pub fn new(body: CellRect) -> Self {
        Self { body }
    }

    /// The header line over the list and the plots.
    #[must_use]
    pub fn header(&self) -> CellRect {
        let b = self.body;
        CellRect::new(b.x, b.y, b.w, 1.min(b.h))
    }

    /// The parameter list, border included.
    #[must_use]
    pub fn list(&self) -> CellRect {
        let b = self.body;
        CellRect::new(
            b.x,
            b.y.saturating_add(1),
            LIST_WIDTH.min(b.w),
            b.h.saturating_sub(1),
        )
    }

    /// The plots column.
    #[must_use]
    pub fn plots(&self) -> CellRect {
        let (b, l) = (self.body, self.list());
        CellRect::new(b.x + l.w, l.y, b.w - l.w, l.h)
    }

    /// The list's interior: one parameter or header row per line.
    #[must_use]
    pub fn inner(&self) -> CellRect {
        self.list().inner()
    }

    /// How many list rows are visible.
    #[must_use]
    pub fn rows(&self) -> u16 {
        self.inner().h
    }

    /// The list row under the absolute cell and its column in the row, when
    /// the cell is inside the list's interior.
    #[must_use]
    pub fn row_cell(&self, col: u16, row: u16) -> Option<(u16, u16)> {
        let (dx, dy) = self.inner().rel(col, row)?;
        Some((dy, dx))
    }

    /// The bar cell (0 is the first) at column `dx` of a list row.
    #[must_use]
    pub fn bar_cell(dx: u16) -> Option<u8> {
        let cell = dx.checked_sub(BAR_X)?;
        (usize::from(cell) < BAR_CELLS).then_some(u8::try_from(cell).unwrap_or(LAST_BAR_CELL))
    }

    /// The value bar of the list row `dy`, in absolute cells.
    #[must_use]
    pub fn bar(&self, dy: u16) -> CellRect {
        let i = self.inner();
        CellRect::new(i.x + BAR_X, i.y + dy, BAR_CELLS as u16, 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_offset_centres_and_clamps() {
        assert_eq!(scroll_offset(50, 0, 20), 0);
        assert_eq!(scroll_offset(50, 10, 20), 0);
        assert_eq!(scroll_offset(50, 25, 20), 15);
        assert_eq!(scroll_offset(50, 49, 20), 30);
        assert_eq!(scroll_offset(10, 9, 20), 0);
        assert_eq!(scroll_offset(10, 9, 0), 9);
    }

    #[test]
    fn rectangles_tile_the_body_below_the_header() {
        let g = InstGeom::new(CellRect::new(0, 4, 100, 25));
        assert_eq!(g.header(), CellRect::new(0, 4, 100, 1));
        assert_eq!(g.list(), CellRect::new(0, 5, 46, 24));
        assert_eq!(g.plots(), CellRect::new(46, 5, 54, 24));
        assert_eq!(g.rows(), 22);
        assert_eq!(g.bar(3), CellRect::new(33, 9, 8, 1));
    }

    #[test]
    fn bar_cells_span_exactly_the_bar() {
        assert_eq!(InstGeom::bar_cell(BAR_X - 1), None);
        assert_eq!(InstGeom::bar_cell(BAR_X), Some(0));
        assert_eq!(InstGeom::bar_cell(BAR_X + 7), Some(7));
        assert_eq!(InstGeom::bar_cell(BAR_X + 8), None);
    }

    #[test]
    fn a_tiny_body_has_no_rows() {
        let g = InstGeom::new(CellRect::default());
        assert_eq!(g.rows(), 0);
        assert_eq!(g.row_cell(0, 0), None);
    }
}
