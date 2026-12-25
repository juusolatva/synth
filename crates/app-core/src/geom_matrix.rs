//! The Mod page's geometry (PLAN.md 6.4, 6.7): a table of the mod slots over
//! the whole width, the sentence about the selected slot and the routings that
//! are always on. The frontend draws from it, so that the pointer can be
//! hit-tested against the same cells.

use project::ids::synth::{MOD_SLOTS, ModField};

use crate::geom::CellRect;
use crate::geom_inst::BAR_CELLS;
use crate::view::ModCell;

/// Offset of the slot number in a line.
const NUMBER_X: u16 = 2;
/// Offsets and widths of the name cells.
const FROM: (u16, u16) = (5, 10);
const TO: (u16, u16) = (17, 11);
const VIA: (u16, u16) = (53, 10);
/// Offset of the amount and its characters; a space and the bar follow.
const AMOUNT_X: u16 = 31;
pub const AMOUNT_CHARS: usize = 8;
const BAR_X: u16 = AMOUNT_X + AMOUNT_CHARS as u16 + 1;
/// Offset of the `A` of an automated amount.
const MARK_X: u16 = BAR_X + BAR_CELLS as u16 + 1;

/// Lines of the page, counted from the top of the inside.
const HEAD_Y: u16 = 0;
const SLOTS_Y: u16 = 1;
const SENTENCE_Y: u16 = SLOTS_Y + MOD_SLOTS as u16 + 1;
/// The most lines the sentence wraps to.
const SENTENCE_LINES: u16 = 2;
const REASON_Y: u16 = SENTENCE_Y + SENTENCE_LINES;
const ALWAYS_Y: u16 = REASON_Y + 2;

/// The Mod page's rectangles. Each one is empty where the panel has no room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatrixGeom {
    panel: CellRect,
}

impl MatrixGeom {
    /// The page drawn in `panel`, border included.
    #[must_use]
    pub fn new(panel: CellRect) -> Self {
        Self { panel }
    }

    #[must_use]
    pub fn panel(&self) -> CellRect {
        self.panel
    }

    /// `h` lines at line `y` of the inside, `w` cells from column `x`.
    fn at(&self, (x, w): (u16, u16), (y, h): (u16, u16)) -> CellRect {
        let i = self.panel.inner();
        CellRect::new(
            i.x.saturating_add(x),
            i.y.saturating_add(y),
            w.min(i.w.saturating_sub(x)),
            h.min(i.h.saturating_sub(y)),
        )
    }

    fn line(&self, x: u16, w: u16, y: u16) -> CellRect {
        self.at((x, w), (y, 1))
    }

    fn column(field: ModField) -> (u16, u16) {
        match field {
            ModField::From => FROM,
            ModField::To => TO,
            ModField::Amount => (AMOUNT_X, BAR_X + BAR_CELLS as u16 - AMOUNT_X),
            ModField::Via => VIA,
        }
    }

    /// The `#` over the slot numbers.
    #[must_use]
    pub fn number_head(&self) -> CellRect {
        self.line(NUMBER_X, 1, HEAD_Y)
    }

    /// The heading of a column.
    #[must_use]
    pub fn head(&self, field: ModField) -> CellRect {
        let (x, w) = Self::column(field);
        self.line(x, w, HEAD_Y)
    }

    /// The number of slot `slot`, counted from 0.
    #[must_use]
    pub fn number(&self, slot: u8) -> CellRect {
        self.line(NUMBER_X, 1, SLOTS_Y + u16::from(slot))
    }

    /// A cell of the table; an amount's holds its value and its bar.
    #[must_use]
    pub fn cell(&self, cell: ModCell) -> CellRect {
        let (x, w) = Self::column(cell.field);
        self.line(x, w, SLOTS_Y + u16::from(cell.slot))
    }

    /// The value bar of the amount of slot `slot`.
    #[must_use]
    pub fn bar(&self, slot: u8) -> CellRect {
        self.line(BAR_X, BAR_CELLS as u16, SLOTS_Y + u16::from(slot))
    }

    /// The `A` of an automated amount.
    #[must_use]
    pub fn mark(&self, slot: u8) -> CellRect {
        self.line(MARK_X, 1, SLOTS_Y + u16::from(slot))
    }

    /// The sentence about the selected slot.
    #[must_use]
    pub fn sentence(&self) -> CellRect {
        self.at((NUMBER_X, u16::MAX), (SENTENCE_Y, SENTENCE_LINES))
    }

    /// Why the selected slot is not heard.
    #[must_use]
    pub fn reason(&self) -> CellRect {
        self.line(NUMBER_X, u16::MAX, REASON_Y)
    }

    /// The heading of the fixed routings and the lines below it.
    #[must_use]
    pub fn always_on(&self) -> CellRect {
        self.at((NUMBER_X, u16::MAX), (ALWAYS_Y, u16::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom_inst::InstGeom;

    #[test]
    fn the_cells_of_a_line_do_not_overlap_and_fit_the_smallest_screen() {
        let page = InstGeom::new(CellRect::new(0, 4, 100, 25)).matrix();
        for slot in 0..MOD_SLOTS {
            let cells = ModField::ALL.map(|field| page.cell(ModCell { slot, field }));
            for pair in cells.windows(2) {
                assert!(pair[0].x + pair[0].w < pair[1].x, "{pair:?}");
            }
            assert!(cells[2].x + cells[2].w < page.mark(slot).x);
            assert!(page.mark(slot).x < cells[3].x);
        }
        // The heading of the fixed routings and all six of them.
        assert!(page.always_on().h >= 7, "{:?}", page.always_on());
    }

    #[test]
    fn a_tiny_body_has_no_cells() {
        let page = InstGeom::new(CellRect::default()).matrix();
        assert_eq!(page.cell(ModCell::default()).h, 0);
        assert_eq!(page.sentence().h, 0);
    }
}
