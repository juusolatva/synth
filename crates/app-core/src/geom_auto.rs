//! The automation panel at the bottom of the Arrangement: a row with the
//! title, then the lane names under the track headers and the graph under the
//! clips, on the same columns. The frontend draws from it and the pointer asks
//! it what a press is on.

use crate::geom::CellRect;
use crate::geom_arr::HEADER_WIDTH;

/// The fewest and the most rows of the graph.
const MIN_GRAPH_ROWS: u16 = 6;
const MAX_GRAPH_ROWS: u16 = 12;

/// The panel's rectangles inside the Arrangement's block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoGeom {
    inner: CellRect,
    /// Rows of the graph.
    rows: u16,
}

impl AutoGeom {
    /// A third of `inner` (the block's interior) for the graph, within its
    /// bounds; `None` where not even the ruler would fit above the panel.
    #[must_use]
    pub fn new(inner: CellRect) -> Option<Self> {
        let rows = (inner.h / 3).clamp(MIN_GRAPH_ROWS, MAX_GRAPH_ROWS);
        (inner.h >= rows + 2).then_some(Self { inner, rows })
    }

    /// Rows of the graph and of the lane list.
    #[must_use]
    pub fn rows(&self) -> u16 {
        self.rows
    }

    /// Rows of the whole panel, the title row included.
    #[must_use]
    pub fn height(&self) -> u16 {
        self.rows + 1
    }

    /// The row that separates the panel and holds its title.
    #[must_use]
    pub fn title(&self) -> CellRect {
        let y = self.inner.y + self.inner.h - self.height();
        CellRect::new(self.inner.x, y, self.inner.w, 1)
    }

    /// The lane names, as wide as the track headers.
    #[must_use]
    pub fn lanes(&self) -> CellRect {
        let width = HEADER_WIDTH.min(self.inner.w);
        CellRect::new(self.inner.x, self.title().y + 1, width, self.rows)
    }

    /// The graph, over the columns of the clips.
    #[must_use]
    pub fn graph(&self) -> CellRect {
        CellRect::new(
            self.inner.x.saturating_add(HEADER_WIDTH),
            self.title().y + 1,
            self.inner.w.saturating_sub(HEADER_WIDTH),
            self.rows,
        )
    }

    /// Whether `(col, row)` is on the graph or on the lane names.
    #[must_use]
    pub fn holds(&self, col: u16, row: u16) -> bool {
        self.lanes().rel(col, row).is_some() || self.graph().rel(col, row).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom_arr::ArrGeom;

    /// The panel of a terminal `w` x `h`, whose body starts under the
    /// transport and tab rows and ends above the status line.
    fn geom(w: u16, h: u16) -> ArrGeom {
        ArrGeom::new(CellRect::new(0, 4, w, h - 5)).with_automation()
    }

    #[test]
    fn the_panel_takes_a_third_and_leaves_the_tracks_above_it() {
        for ((w, h), rows, tracks) in [((100, 30), 7, 7), ((190, 40), 11, 10)] {
            let geom = geom(w, h);
            let panel = geom.automation().unwrap();
            assert_eq!((panel.rows(), geom.lane_rows()), (rows, tracks), "{w}x{h}");
            let lanes = geom.lanes();
            assert!(lanes.y + lanes.h <= panel.title().y, "{w}x{h}");
            assert_eq!(panel.graph().x, lanes.x);
            assert_eq!(panel.graph().w, lanes.w);
            let bottom = geom.inner().y + geom.inner().h;
            assert_eq!(panel.graph().y + panel.graph().h, bottom);
        }
    }

    #[test]
    fn the_rows_have_bounds_and_a_tiny_body_has_no_panel() {
        assert_eq!(geom(100, 24).automation().unwrap().rows(), 6);
        assert_eq!(geom(100, 80).automation().unwrap().rows(), 12);
        for h in [5, 6, 12, 14] {
            assert_eq!(geom(100, h).automation(), None, "{h}");
        }
        assert!(geom(10, 30).automation().is_some(), "narrow is not tiny");
    }

    #[test]
    fn a_press_is_on_the_names_or_the_graph_only() {
        let panel = geom(100, 30).automation().unwrap();
        let (title, graph) = (panel.title(), panel.graph());
        assert!(panel.holds(1, graph.y));
        assert!(panel.holds(graph.x, graph.y + graph.h - 1));
        assert!(!panel.holds(graph.x, title.y), "the title row");
        assert!(!panel.holds(0, graph.y), "the border");
        assert!(!panel.holds(graph.x, graph.y + graph.h), "the border");
    }
}
