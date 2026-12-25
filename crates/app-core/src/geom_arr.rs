//! The Arrangement screen's geometry (PLAN.md 6.4, 6.7): where the header
//! column, the ruler and the track rows lie inside the screen's body. The
//! frontend draws from it and the pointer hit-test inverts it, so the two
//! cannot drift.

use crate::geom::CellRect;
use crate::geom_auto::AutoGeom;

/// Width of the track header column.
pub const HEADER_WIDTH: u16 = 15;
/// Rows of one track: the clip row and the preview row.
pub const TRACK_ROWS: u16 = 2;

/// A cell of the clip area: its time column and visible track row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneCell {
    pub col: u16,
    /// Visible track row, counted from the first shown track.
    pub track: u16,
}

/// The Arrangement body's rectangles. `body` is the screen's block, border
/// included; inside it come the ruler row, two rows per track and, while it
/// is open, the automation panel at the bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArrGeom {
    inner: CellRect,
    automation: Option<AutoGeom>,
}

impl ArrGeom {
    #[must_use]
    pub fn new(body: CellRect) -> Self {
        Self {
            inner: body.inner(),
            automation: None,
        }
    }

    /// The same body with the automation panel at its bottom, if it has the
    /// rows for one.
    #[must_use]
    pub fn with_automation(mut self) -> Self {
        self.automation = AutoGeom::new(self.inner);
        self
    }

    /// The automation panel, while it is open.
    #[must_use]
    pub fn automation(&self) -> Option<AutoGeom> {
        self.automation
    }

    /// The block's interior: ruler row, header column and lanes.
    #[must_use]
    pub fn inner(&self) -> CellRect {
        self.inner
    }

    /// Time columns of the clip area.
    #[must_use]
    pub fn lane_cols(&self) -> u16 {
        self.inner.w.saturating_sub(HEADER_WIDTH)
    }

    /// Whole track rows that fit under the ruler.
    #[must_use]
    pub fn lane_rows(&self) -> u16 {
        let panel = self.automation.map_or(0, |a| a.height());
        self.inner.h.saturating_sub(1 + panel) / TRACK_ROWS
    }

    /// `(columns, track rows)` for the frontend's viewport report.
    #[must_use]
    pub fn viewport_counts(&self) -> (u16, u16) {
        (self.lane_cols(), self.lane_rows())
    }

    /// The whole ruler row, header columns included.
    #[must_use]
    pub fn ruler_row(&self) -> CellRect {
        CellRect::new(self.inner.x, self.inner.y, self.inner.w, 1)
    }

    /// The clip area: the time columns and `lane_rows` track rows.
    #[must_use]
    pub fn lanes(&self) -> CellRect {
        CellRect::new(
            self.inner.x.saturating_add(HEADER_WIDTH),
            self.inner.y.saturating_add(1),
            self.lane_cols(),
            self.lane_rows() * TRACK_ROWS,
        )
    }

    /// The first screen row of visible track `track`.
    #[must_use]
    pub fn track_top(&self, track: u16) -> u16 {
        self.inner
            .y
            .saturating_add(1)
            .saturating_add(track.saturating_mul(TRACK_ROWS))
    }

    /// The header cells of visible track `track`.
    #[must_use]
    pub fn header(&self, track: u16) -> CellRect {
        CellRect::new(
            self.inner.x,
            self.track_top(track),
            HEADER_WIDTH,
            TRACK_ROWS,
        )
    }

    /// The clip-area cell under `(col, row)`, either of a track's two rows.
    #[must_use]
    pub fn lane_cell(&self, col: u16, row: u16) -> Option<LaneCell> {
        let (dx, dy) = self.lanes().rel(col, row)?;
        Some(LaneCell {
            col: dx,
            track: dy / TRACK_ROWS,
        })
    }

    /// The visible track whose header holds `(col, row)`.
    #[must_use]
    pub fn header_track(&self, col: u16, row: u16) -> Option<u16> {
        let headers = CellRect::new(
            self.inner.x,
            self.inner.y.saturating_add(1),
            HEADER_WIDTH.min(self.inner.w),
            self.lane_rows() * TRACK_ROWS,
        );
        let (_, dy) = headers.rel(col, row)?;
        Some(dy / TRACK_ROWS)
    }

    /// The time column under `(col, row)` when the cell is on the ruler row
    /// inside the clip area.
    #[must_use]
    pub fn ruler_col(&self, col: u16, row: u16) -> Option<u16> {
        let ruler = CellRect::new(self.lanes().x, self.inner.y, self.lane_cols(), 1);
        ruler.rel(col, row).map(|(dx, _)| dx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A body that starts under the transport (3) and tabs (1) rows.
    fn body(w: u16, h: u16) -> CellRect {
        CellRect::new(0, 4, w, h)
    }

    /// Golden numbers of the old `tui::ui::arrangement::viewport` at the
    /// minimum size (body 25 rows) and at 120x36 (body 31 rows), plus the
    /// tiny bodies it saturated on.
    #[test]
    fn arr_geom_counts_equal_old_viewport() {
        let counts = |w, h| ArrGeom::new(body(w, h)).viewport_counts();
        assert_eq!(counts(100, 25), (83, 11));
        assert_eq!(counts(120, 31), (103, 14));
        assert_eq!(counts(10, 2), (0, 0));
        assert_eq!(counts(1, 1), (0, 0));
        assert_eq!(counts(16, 3), (0, 0));
    }

    #[test]
    fn rectangles_follow_the_border_header_and_ruler() {
        let g = ArrGeom::new(body(100, 25));
        assert_eq!(g.inner(), CellRect::new(1, 5, 98, 23));
        assert_eq!(g.ruler_row(), CellRect::new(1, 5, 98, 1));
        assert_eq!(g.lanes(), CellRect::new(16, 6, 83, 22));
        assert_eq!(g.header(1), CellRect::new(1, 8, 15, 2));
    }

    #[test]
    fn cells_map_to_lane_header_and_ruler() {
        let g = ArrGeom::new(body(100, 25));
        assert_eq!(g.lane_cell(16, 6), Some(LaneCell { col: 0, track: 0 }));
        assert_eq!(g.lane_cell(18, 7), Some(LaneCell { col: 2, track: 0 }));
        assert_eq!(g.lane_cell(16, 8), Some(LaneCell { col: 0, track: 1 }));
        assert_eq!(g.lane_cell(15, 6), None, "the header is not a lane");
        assert_eq!(g.lane_cell(16, 5), None, "the ruler is not a lane");
        assert_eq!(g.lane_cell(99, 6), None, "the right border");
        assert_eq!(g.lane_cell(16, 28), None, "below the last whole track row");
        assert_eq!(g.header_track(1, 6), Some(0));
        assert_eq!(g.header_track(15, 9), Some(1));
        assert_eq!(g.header_track(16, 6), None);
        assert_eq!(g.ruler_col(16, 5), Some(0));
        assert_eq!(g.ruler_col(15, 5), None);
        assert_eq!(g.ruler_col(16, 6), None);
    }
}
