//! Cell geometry shared by the screens' pointer hit-tests (PLAN.md 6.7,
//! M12b). Positions are absolute 0-based terminal cells, the same ones a
//! [`crate::Pointer`] carries.

/// A terminal cell, as a column and a row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CellPos {
    pub x: u16,
    pub y: u16,
}

impl CellPos {
    #[must_use]
    pub const fn new(x: u16, y: u16) -> Self {
        Self { x, y }
    }
}

/// A rectangle of terminal cells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CellRect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

impl CellRect {
    #[must_use]
    pub const fn new(x: u16, y: u16, w: u16, h: u16) -> Self {
        Self { x, y, w, h }
    }

    /// Whether the absolute cell `(col, row)` is inside.
    #[must_use]
    pub fn contains(&self, col: u16, row: u16) -> bool {
        self.rel(col, row).is_some()
    }

    /// The cell's offset from the top-left corner, when it is inside.
    #[must_use]
    pub fn rel(&self, col: u16, row: u16) -> Option<(u16, u16)> {
        let (dx, dy) = (col.checked_sub(self.x)?, row.checked_sub(self.y)?);
        (dx < self.w && dy < self.h).then_some((dx, dy))
    }

    /// The rectangle inside a one-cell border (empty when too small).
    #[must_use]
    pub fn inner(&self) -> Self {
        Self {
            x: self.x.saturating_add(1),
            y: self.y.saturating_add(1),
            w: self.w.saturating_sub(2),
            h: self.h.saturating_sub(2),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_is_none_outside_and_exact_on_the_edges() {
        let r = CellRect::new(3, 2, 4, 2);
        assert_eq!(r.rel(3, 2), Some((0, 0)));
        assert_eq!(r.rel(6, 3), Some((3, 1)));
        for (col, row) in [(2, 2), (3, 1), (7, 2), (3, 4)] {
            assert_eq!(r.rel(col, row), None, "{col},{row}");
        }
        assert!(!CellRect::default().contains(0, 0));
    }

    #[test]
    fn inner_shrinks_by_the_border_and_saturates() {
        assert_eq!(
            CellRect::new(1, 4, 10, 6).inner(),
            CellRect::new(2, 5, 8, 4)
        );
        assert_eq!(CellRect::new(0, 0, 1, 1).inner().w, 0);
    }
}
