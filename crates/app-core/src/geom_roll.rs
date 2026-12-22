//! The Pattern screen's geometry (PLAN.md 6.4, 6.7): where the piano keys,
//! the ruler, the grid and the velocity lane lie inside the screen's body.
//! The frontend draws from it and the pointer hit-test inverts it, so the two
//! cannot drift.

use crate::geom::CellRect;

/// Width of the piano-key column ("C#-1 ").
pub const KEY_WIDTH: u16 = 5;
/// Columns taken by the border.
pub const BORDER_COLS: u16 = 2;
/// Rows used by the border (2) and the ruler (1).
pub const CHROME_ROWS: u16 = 3;
/// Bar rows of the velocity lane (its separator line comes on top).
pub const LANE_ROWS: u8 = 3;

/// The Pattern body's rectangles. `body` is the screen's block, border
/// included; inside it come the ruler row, the pitch rows and, under them,
/// the velocity lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RollGeom {
    body: CellRect,
    inner: CellRect,
    lane_rows: u8,
}

impl RollGeom {
    /// The geometry of `body` with a velocity lane of `lane_rows` bar rows
    /// (0 for none).
    #[must_use]
    pub fn new(body: CellRect, lane_rows: u8) -> Self {
        Self {
            body,
            inner: body.inner(),
            lane_rows,
        }
    }

    /// The block's interior: ruler, keys, grid and lane.
    #[must_use]
    pub fn inner(&self) -> CellRect {
        self.inner
    }

    /// Rows the lane takes below the grid: its separator and its bars, as
    /// far as they fit (the ruler and one pitch row stay).
    #[must_use]
    pub fn lane_height(&self) -> u16 {
        if self.lane_rows == 0 {
            0
        } else {
            (1 + u16::from(self.lane_rows)).min(self.inner.h.saturating_sub(2))
        }
    }

    /// The ruler and the pitch rows.
    #[must_use]
    pub fn roll_area(&self) -> CellRect {
        let i = self.inner;
        CellRect::new(i.x, i.y, i.w, i.h - self.lane_height())
    }

    /// The velocity lane: its separator row and its bar rows.
    #[must_use]
    pub fn lane_area(&self) -> CellRect {
        let (i, h) = (self.inner, self.lane_height());
        CellRect::new(i.x, i.y + (i.h - h), i.w, h)
    }

    /// The ruler row over the grid (the key column has no ruler).
    #[must_use]
    pub fn ruler_row(&self) -> CellRect {
        let i = self.inner;
        CellRect::new(
            i.x.saturating_add(KEY_WIDTH),
            i.y,
            i.w.saturating_sub(KEY_WIDTH),
            1.min(i.h),
        )
    }

    /// The most the grid can show: time columns right of the keys and the
    /// pitch rows under the ruler. A view may report fewer.
    #[must_use]
    pub fn grid(&self) -> CellRect {
        let roll = self.roll_area();
        CellRect::new(
            roll.x.saturating_add(KEY_WIDTH),
            roll.y.saturating_add(1),
            roll.w.saturating_sub(KEY_WIDTH),
            roll.h.saturating_sub(1),
        )
    }

    /// The piano keys, one cell per pitch row.
    #[must_use]
    pub fn keys(&self) -> CellRect {
        let grid = self.grid();
        CellRect::new(self.inner.x, grid.y, KEY_WIDTH.min(self.inner.w), grid.h)
    }

    /// `(columns, pitch rows)` for the frontend's viewport report: what fits
    /// in `body` with the lane shown, at least one row.
    #[must_use]
    pub fn viewport_counts(&self) -> (u16, u8) {
        let lane = if self.lane_rows == 0 {
            0
        } else {
            1 + u16::from(self.lane_rows)
        };
        let rows = self.body.h.saturating_sub(CHROME_ROWS + lane);
        (
            self.body.w.saturating_sub(BORDER_COLS + KEY_WIDTH),
            u8::try_from(rows).unwrap_or(u8::MAX).max(1),
        )
    }

    /// The grid cell under `(col, row)`: its offset from the grid's top-left
    /// corner (window column, pitch row below the top row).
    #[must_use]
    pub fn grid_cell(&self, col: u16, row: u16) -> Option<(u16, u16)> {
        self.grid().rel(col, row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geom(w: u16, h: u16) -> RollGeom {
        RollGeom::new(CellRect::new(0, 4, w, h), LANE_ROWS)
    }

    /// Golden numbers of the old `tui::ui::piano_roll::viewport` for bodies
    /// of 120x36, the 100x30 minimum (body 25 rows) and tiny ones.
    #[test]
    fn roll_geom_counts_equal_old_viewport() {
        assert_eq!(geom(120, 36).viewport_counts(), (113, 29));
        assert_eq!(geom(100, 25).viewport_counts(), (93, 18));
        assert_eq!(geom(10, 2).viewport_counts().1, 1);
        assert_eq!(geom(3, 2).viewport_counts().0, 0);
        assert_eq!(geom(1, 1).viewport_counts(), (0, 1));
    }

    #[test]
    fn rectangles_follow_the_border_ruler_keys_and_lane() {
        let g = geom(100, 25);
        assert_eq!(g.inner(), CellRect::new(1, 5, 98, 23));
        assert_eq!(g.lane_height(), 4);
        assert_eq!(g.roll_area(), CellRect::new(1, 5, 98, 19));
        assert_eq!(g.lane_area(), CellRect::new(1, 24, 98, 4));
        assert_eq!(g.ruler_row(), CellRect::new(6, 5, 93, 1));
        assert_eq!(g.grid(), CellRect::new(6, 6, 93, 18));
        assert_eq!(g.keys(), CellRect::new(1, 6, 5, 18));
        assert_eq!(g.grid_cell(6, 6), Some((0, 0)));
        assert_eq!(g.grid_cell(5, 6), None, "the key gutter");
        assert_eq!(g.grid_cell(6, 5), None, "the ruler");
        assert_eq!(g.grid_cell(6, 24), None, "the lane");
    }

    #[test]
    fn the_lane_gives_way_in_a_tiny_body() {
        let g = RollGeom::new(CellRect::new(0, 0, 20, 5), LANE_ROWS);
        assert_eq!(g.lane_height(), 1, "the ruler and one pitch row stay");
        let none = RollGeom::new(CellRect::new(0, 0, 20, 12), 0);
        assert_eq!(none.lane_height(), 0);
        assert_eq!(none.viewport_counts(), (13, 9));
    }
}
