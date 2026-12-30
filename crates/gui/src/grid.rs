//! The window as a grid of cells. The geometry and the hit-tests of app-core
//! are in cells, so the GUI keeps a grid one monospace character wide and one
//! line high. What is drawn inside a cell is free to be finer.

use app_core::{
    ArrGeom, CellPos, CellRect, InstGeom, LANE_ROWS, MixerViewport, RollGeom, Spot, Viewport,
    Within,
};
use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

/// The smallest grid the layout is designed for (PLAN.md 6.4).
pub const MIN_COLS: u16 = 100;
pub const MIN_ROWS: u16 = 30;
/// Rows of the transport bar.
pub const TRANSPORT_ROWS: u16 = 3;

/// The cells of the window, from its top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    /// The size of a cell in points.
    pub cell: Vec2,
    pub cols: u16,
    pub rows: u16,
}

/// The bands of the window, from the top.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Areas {
    pub transport: CellRect,
    pub tabs: CellRect,
    pub body: CellRect,
    /// The status line, or the command line while it is open.
    pub status: CellRect,
}

/// How many whole cells of `cell` points fit in `room`.
fn whole(room: f32, cell: f32) -> u16 {
    // The cast saturates, and NaN gives 0.
    (room / cell.max(1.0)).floor() as u16
}

impl Grid {
    /// The grid of a window of `window` points.
    #[must_use]
    pub fn new(window: Vec2, cell: Vec2) -> Self {
        Self {
            cell,
            cols: whole(window.x, cell.x),
            rows: whole(window.y, cell.y),
        }
    }

    /// The whole grid.
    #[must_use]
    pub fn area(&self) -> CellRect {
        CellRect::new(0, 0, self.cols, self.rows)
    }

    #[must_use]
    pub fn too_small(&self) -> bool {
        self.cols < MIN_COLS || self.rows < MIN_ROWS
    }

    #[must_use]
    pub fn areas(&self) -> Areas {
        let band = |y: u16, h: u16| CellRect::new(0, y, self.cols, h);
        let body_y = TRANSPORT_ROWS + 1;
        let body_h = self.rows.saturating_sub(body_y + 1);
        Areas {
            transport: band(0, TRANSPORT_ROWS),
            tabs: band(TRANSPORT_ROWS, 1),
            body: band(body_y, body_h),
            status: band(body_y + body_h, 1),
        }
    }

    /// The top-left corner of a cell; fractions lie inside it.
    #[must_use]
    pub fn at(&self, col: f32, row: f32) -> Pos2 {
        pos2(col * self.cell.x, row * self.cell.y)
    }

    #[must_use]
    pub fn rect(&self, cells: CellRect) -> Rect {
        let size = vec2(f32::from(cells.w), f32::from(cells.h)) * self.cell;
        Rect::from_min_size(self.at(f32::from(cells.x), f32::from(cells.y)), size)
    }

    /// The cell under `pos`; a position outside the grid gives the nearest one,
    /// as a drag that leaves the window needs.
    #[must_use]
    pub fn cell_at(&self, pos: Pos2) -> CellPos {
        CellPos::new(
            whole(pos.x, self.cell.x).min(self.cols.saturating_sub(1)),
            whole(pos.y, self.cell.y).min(self.rows.saturating_sub(1)),
        )
    }

    /// The cell under `pos` and the place in it. Outside the grid it is the
    /// nearest place inside.
    #[must_use]
    pub fn spot_at(&self, pos: Pos2) -> Spot {
        let cell = self.cell_at(pos);
        // The cast saturates, and NaN gives 0.
        let part = |at: f32, cell: u16, size: f32| {
            ((at / size.max(1.0) - f32::from(cell)) * 256.0).floor() as u8
        };
        Spot {
            col: cell.x,
            row: cell.y,
            within: Some(Within {
                x: part(pos.x, cell.x, self.cell.x),
                y: part(pos.y, cell.y, self.cell.y),
            }),
        }
    }

    /// The help overlay with its border.
    #[must_use]
    pub fn help(&self) -> CellRect {
        self.centred(self.cols.saturating_sub(8), self.rows.saturating_sub(2))
    }

    /// `w` x `h` cells, or as many as there are, in the middle.
    #[must_use]
    pub fn centred(&self, w: u16, h: u16) -> CellRect {
        let (w, h) = (w.min(self.cols), h.min(self.rows));
        CellRect::new((self.cols - w) / 2, (self.rows - h) / 2, w, h)
    }

    /// What the screens can show, for `App::set_viewport`.
    #[must_use]
    pub fn viewport(&self) -> Viewport {
        let body = self.areas().body;
        let (arr_cols, arr_tracks) = ArrGeom::new(body).viewport_counts();
        let (roll_cols, roll_rows) = RollGeom::new(body, LANE_ROWS).viewport_counts();
        let help = self.help().inner();
        Viewport {
            roll_cols,
            roll_rows,
            lane_rows: LANE_ROWS,
            arr_cols,
            arr_tracks,
            mixer: MixerViewport::fit(body),
            inst_rows: InstGeom::new(body).rows(),
            help_rows: help.h,
            help_cols: help.w,
            area: self.area(),
            body,
            too_small: self.too_small(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> Grid {
        Grid::new(vec2(805.0, 545.0), vec2(8.0, 18.0))
    }

    #[test]
    fn a_window_holds_whole_cells() {
        let grid = grid();
        assert_eq!((grid.cols, grid.rows), (100, 30));
        assert!(!grid.too_small());
        assert!(Grid::new(vec2(799.0, 545.0), grid.cell).too_small());
        assert_eq!(
            Grid::new(vec2(-5.0, f32::NAN), grid.cell).area(),
            CellRect::default()
        );
    }

    #[test]
    fn the_bands_fill_the_window() {
        let areas = grid().areas();
        assert_eq!(areas.tabs, CellRect::new(0, 3, 100, 1));
        assert_eq!(areas.body, CellRect::new(0, 4, 100, 25));
        assert_eq!(areas.status, CellRect::new(0, 29, 100, 1));
    }

    #[test]
    fn a_cell_holds_every_position_drawn_in_it() {
        let grid = grid();
        for (col, row) in [(0, 0), (17, 6), (99, 29)] {
            let rect = grid.rect(CellRect::new(col, row, 1, 1));
            for pos in [
                rect.min + vec2(0.1, 0.1),
                rect.center(),
                rect.max - vec2(0.1, 0.1),
            ] {
                assert_eq!(grid.cell_at(pos), CellPos::new(col, row), "{pos:?}");
            }
        }
    }

    #[test]
    fn outside_the_window_the_nearest_cell_counts() {
        let grid = grid();
        assert_eq!(grid.cell_at(pos2(-40.0, 9_000.0)), CellPos::new(0, 29));
        assert_eq!(grid.cell_at(pos2(804.0, -1.0)), CellPos::new(99, 0));
    }

    #[test]
    fn a_place_in_a_cell_is_told_in_256ths() {
        let grid = grid();
        let place = |x: f32, y: f32| {
            let spot = grid.spot_at(pos2(x, y));
            let within = spot.within.unwrap();
            (spot.col, spot.row, within.x, within.y)
        };
        assert_eq!(place(8.0, 36.0), (1, 2, 0, 0));
        assert_eq!(place(12.0, 40.5), (1, 2, 128, 64));
        assert_eq!(place(-40.0, 9_000.0), (0, 29, 0, 255));
    }

    #[test]
    fn an_empty_window_has_a_viewport() {
        let viewport = Grid::new(Vec2::ZERO, vec2(8.0, 18.0)).viewport();
        assert!(viewport.too_small);
    }
}
