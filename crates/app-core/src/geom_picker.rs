//! Geometry of the picker overlay (PLAN.md 6.7): where its box and rows lie in
//! the terminal. The renderer draws from it and the pointer hit-tests it.

use crate::geom::CellRect;

/// Width of the box, borders included.
const PICKER_WIDTH: u16 = 36;

/// The box in the middle of the terminal and the items it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickerGeom {
    /// The box, border included.
    pub rect: CellRect,
    /// The item on the first row.
    pub first: usize,
    items: usize,
}

impl PickerGeom {
    /// The picker of `items` items on a terminal of `area`, scrolled so that
    /// the `selected` one shows.
    #[must_use]
    pub fn new(area: CellRect, items: usize, selected: usize) -> Self {
        let w = PICKER_WIDTH.min(area.w);
        let h = u16::try_from(items)
            .unwrap_or(u16::MAX)
            .saturating_add(2)
            .min(area.h);
        let rect = CellRect::new(area.x + (area.w - w) / 2, area.y + (area.h - h) / 2, w, h);
        let rows = usize::from(rect.inner().h).max(1);
        Self {
            rect,
            first: selected.saturating_sub(rows - 1),
            items,
        }
    }

    /// The items shown, from the top row down.
    #[must_use]
    pub fn shown(&self) -> std::ops::Range<usize> {
        let end = self.first + usize::from(self.rect.inner().h);
        self.first..end.min(self.items)
    }

    /// The item drawn on the absolute cell `(col, row)`.
    #[must_use]
    pub fn item_at(&self, col: u16, row: u16) -> Option<usize> {
        let (_, dy) = self.rect.inner().rel(col, row)?;
        self.shown().nth(usize::from(dy))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: CellRect = CellRect::new(0, 0, 100, 30);

    #[test]
    fn the_box_is_centred_and_each_row_is_its_item() {
        let geom = PickerGeom::new(AREA, 4, 0);
        assert_eq!(geom.rect, CellRect::new(32, 12, 36, 6));
        for item in 0..4 {
            let row = 13 + u16::try_from(item).unwrap();
            assert_eq!(geom.item_at(33, row), Some(item));
            assert_eq!(geom.item_at(66, row), Some(item));
        }
        for (col, row) in [(32, 13), (67, 13), (40, 12), (40, 17), (0, 0)] {
            assert_eq!(geom.item_at(col, row), None, "{col},{row}");
        }
    }

    #[test]
    fn a_long_list_shows_the_selected_item_on_its_last_row() {
        let geom = PickerGeom::new(AREA, 40, 39);
        assert_eq!(geom.shown(), 12..40);
        assert_eq!(geom.item_at(40, 1), Some(12));
        assert_eq!(geom.item_at(40, 28), Some(39));
    }

    #[test]
    fn no_terminal_has_no_items() {
        let geom = PickerGeom::new(CellRect::default(), 4, 0);
        assert_eq!(geom.item_at(0, 0), None);
    }
}
