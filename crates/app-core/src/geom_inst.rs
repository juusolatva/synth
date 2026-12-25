//! The Instrument screen's geometry (PLAN.md 6.4, 6.7): the one-line header,
//! the parameter list on the left and the plots on the right, where a row's
//! value bar and remove mark lie, the page names, the pad arrows and the
//! effect editor. The frontend draws from it and the pointer hit-test inverts
//! it, so the two cannot drift.

use crate::geom::CellRect;
use crate::geom_matrix::MatrixGeom;
use crate::mixer_editor_view::InsertEditorView;
use crate::view::{InstPage, InstrumentView};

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
/// Offset of the `x` of an effect or send row: the bar and a space.
pub(crate) const REMOVE_X: u16 = BAR_X + BAR_CELLS as u16 + 1;
/// Characters of the return's name in a send row's label; a space and `pre`
/// or `post` follow.
pub(crate) const SEND_NAME_CHARS: usize = 14;
/// What the header of a drum track starts with: the previous and next pad.
pub const PAD_ARROWS: &str = " < >  ";
/// The offsets of `<` and `>` in [`PAD_ARROWS`].
const ARROW_X: (u16, u16) = (1, 3);
/// The offset from the list's left edge and the width of each name in the
/// title of [`page_title`], brackets and `*` included.
const SOUND_NAME: (u16, u16) = (2, 7);
const MOD_NAME: (u16, u16) = (10, 5);
const CHANNEL_NAME: (u16, u16) = (16, 10);
/// The mark that closes the effect editor.
pub const CLOSE_MARK: &str = "[x]";
/// The bar's last cell (cells count from 0).
pub const LAST_BAR_CELL: u8 = (BAR_CELLS - 1) as u8;

/// The list's title: the three pages, the shown one in brackets, `Channel*`
/// when the channel is not at its default.
#[must_use]
pub fn page_title(view: &InstrumentView) -> String {
    let star = if view.channel_changed { "*" } else { "" };
    let name = |page, name: &str| {
        if view.page == page {
            format!("[{name}]")
        } else {
            format!(" {name} ")
        }
    };
    // Each name has a cell for its bracket, so that none moves.
    format!(
        " {} {} {} ",
        name(InstPage::Sound, "Sound"),
        name(InstPage::Mod, "Mod"),
        name(InstPage::Channel, &format!("Channel{star}")),
    )
}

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

    /// Where the name of `page` is in the top border of the list, or of the
    /// Mod page's table.
    #[must_use]
    pub fn page_name(&self, page: InstPage) -> CellRect {
        let list = self.list();
        let (x, w) = match page {
            InstPage::Sound => SOUND_NAME,
            InstPage::Mod => MOD_NAME,
            InstPage::Channel => CHANNEL_NAME,
        };
        CellRect::new(list.x + x, list.y, w, 1.min(list.h))
    }

    /// The `>` (`next`) or `<` of a drum track's header.
    #[must_use]
    pub fn pad_arrow(&self, next: bool) -> CellRect {
        let header = self.header();
        let x = if next { ARROW_X.1 } else { ARROW_X.0 };
        CellRect::new(header.x + x, header.y, 1, header.h)
    }

    /// The effect editor's panel, over the plots.
    #[must_use]
    pub fn editor(&self, view: &InsertEditorView) -> EditorGeom {
        EditorGeom::new(self.plots(), view)
    }

    /// The plots column.
    #[must_use]
    pub fn plots(&self) -> CellRect {
        let (b, l) = (self.body, self.list());
        CellRect::new(b.x + l.w, l.y, b.w - l.w, l.h)
    }

    /// The Mod page's table, over the whole width below the header.
    #[must_use]
    pub fn matrix(&self) -> MatrixGeom {
        let (b, l) = (self.body, self.list());
        MatrixGeom::new(CellRect::new(b.x, l.y, b.w, l.h))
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

/// The lines of an insert editor in its panel: the `state` line, the key
/// line, the parameter rows that are in view and the typed value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorGeom {
    panel: CellRect,
    /// The editor has a `state` line between two blank ones.
    state: bool,
    /// Lines above the first parameter.
    lead: u16,
    /// Index of the first parameter shown.
    first: usize,
    /// How many parameter lines there is room for.
    room: u16,
    /// How many parameters there are.
    total: usize,
}

/// Lines of the `state` block: blank, `state`, blank.
const STATE_LINES: u16 = 3;

impl EditorGeom {
    /// The editor drawn over `panel`, border included.
    #[must_use]
    pub fn new(panel: CellRect, view: &InsertEditorView) -> Self {
        let state = view.state.is_some();
        let lead = u16::from(view.key.is_some()) + if state { STATE_LINES } else { 0 };
        let reserved = u16::from(view.entry.is_some());
        let room = panel.inner().h.saturating_sub(lead + reserved);
        Self {
            panel,
            state,
            lead,
            first: scroll_offset(view.rows.len(), view.selected, usize::from(room)),
            room,
            total: view.rows.len(),
        }
    }

    /// The whole panel, border included.
    #[must_use]
    pub fn panel(&self) -> CellRect {
        self.panel
    }

    /// The parameters in view, by index.
    #[must_use]
    pub fn visible(&self) -> std::ops::Range<usize> {
        self.first..self.total.min(self.first + usize::from(self.room))
    }

    /// The `state` line, which bypasses.
    #[must_use]
    pub fn state_line(&self) -> Option<CellRect> {
        let i = self.panel.inner();
        (self.state && i.h > 1).then(|| CellRect::new(i.x, i.y + 1, i.w, 1))
    }

    /// The `[x]` in the top border, on the editor that has a `state` line.
    #[must_use]
    pub fn close(&self) -> Option<CellRect> {
        let p = self.panel;
        let width = CLOSE_MARK.len() as u16;
        (self.state && p.w > width + 2).then(|| CellRect::new(p.x + p.w - width - 2, p.y, width, 1))
    }

    /// The parameter under the absolute cell and the cell's column in its row.
    #[must_use]
    pub fn row_cell(&self, (col, row): (u16, u16)) -> Option<(usize, u16)> {
        let (dx, dy) = self.panel.inner().rel(col, row)?;
        let index = self.first + usize::from(dy.checked_sub(self.lead)?);
        self.visible().contains(&index).then_some((index, dx))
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
