//! Geometry of the picker overlay (PLAN.md 6.7): where its box and rows lie in
//! the terminal. The renderer draws from it and the pointer hit-tests it.

use crate::geom::CellRect;

/// Width of the box, borders included.
const PICKER_WIDTH: u16 = 38;
/// Its width with second texts: beside the longest one a name of the longest
/// length fits.
const WIDE_PICKER_WIDTH: u16 = 57;

/// What the box is made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickerShape {
    pub items: usize,
    pub selected: usize,
    /// Some item has a second text at its right.
    pub details: bool,
}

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
    /// The picker of this `shape` on a terminal of `area`, scrolled so that
    /// the selected item shows. The status line, which is the last row and has
    /// the messages about an item, stays free, and so does the first.
    #[must_use]
    pub fn new(area: CellRect, shape: PickerShape) -> Self {
        let width = if shape.details {
            WIDE_PICKER_WIDTH
        } else {
            PICKER_WIDTH
        };
        let w = width.min(area.w);
        let h = u16::try_from(shape.items)
            .unwrap_or(u16::MAX)
            .saturating_add(2)
            .min(area.h.saturating_sub(2));
        let rect = CellRect::new(area.x + (area.w - w) / 2, area.y + (area.h - h) / 2, w, h);
        let rows = usize::from(rect.inner().h).max(1);
        Self {
            rect,
            first: shape.selected.saturating_sub(rows - 1),
            items: shape.items,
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

    fn shape(items: usize, selected: usize) -> PickerShape {
        PickerShape {
            items,
            selected,
            details: false,
        }
    }

    #[test]
    fn second_texts_make_the_box_wider_as_far_as_there_is_room() {
        let details = PickerShape {
            details: true,
            ..shape(4, 0)
        };
        let rect = PickerGeom::new(AREA, details).rect;
        assert_eq!(rect, CellRect::new(21, 12, 57, 6));
        let narrow = CellRect::new(0, 0, 40, 30);
        assert_eq!(PickerGeom::new(narrow, details).rect.w, 40);
    }

    #[test]
    fn the_box_is_centred_and_each_row_is_its_item() {
        let geom = PickerGeom::new(AREA, shape(4, 0));
        assert_eq!(geom.rect, CellRect::new(31, 12, 38, 6));
        for item in 0..4 {
            let row = 13 + u16::try_from(item).unwrap();
            assert_eq!(geom.item_at(32, row), Some(item));
            assert_eq!(geom.item_at(67, row), Some(item));
        }
        for (col, row) in [(31, 13), (68, 13), (40, 12), (40, 17), (0, 0)] {
            assert_eq!(geom.item_at(col, row), None, "{col},{row}");
        }
    }

    #[test]
    fn a_long_list_shows_the_selected_item_on_its_last_row() {
        let geom = PickerGeom::new(AREA, shape(40, 39));
        assert_eq!(geom.shown(), 14..40);
        assert_eq!(geom.item_at(40, 2), Some(14));
        assert_eq!(geom.item_at(40, 27), Some(39));
        assert_eq!((geom.rect.y, geom.rect.h), (1, 28));
    }

    #[test]
    fn no_terminal_has_no_items() {
        let geom = PickerGeom::new(CellRect::default(), shape(4, 0));
        assert_eq!(geom.item_at(0, 0), None);
    }
}
