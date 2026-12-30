//! Drawing in cells: text on the grid, and shapes at fractions of a cell.

use app_core::{CellPos, CellRect};
use eframe::egui::{Align2, Color32, CornerRadius, Painter, Rect, Stroke, StrokeKind, pos2, vec2};

use super::{LEADING, font, theme};
use crate::grid::Grid;

/// The corner radius of blocks, in points.
const ROUND: f32 = 3.0;

pub(super) struct Pen<'a> {
    painter: &'a Painter,
    grid: Grid,
}

impl<'a> Pen<'a> {
    pub(super) fn new(painter: &'a Painter, grid: Grid) -> Self {
        Self { painter, grid }
    }

    pub(super) fn grid(&self) -> &Grid {
        &self.grid
    }

    /// egui's painter, for shapes that are not in cells.
    pub(super) fn painter(&self) -> &Painter {
        self.painter
    }

    pub(super) fn background(&self) {
        let all = self.painter.clip_rect();
        self.painter.rect_filled(all, 0.0, theme::BACKGROUND);
    }

    pub(super) fn fill(&self, cells: CellRect, colour: Color32) {
        self.block(self.grid.rect(cells), colour);
    }

    /// A filled rectangle in points.
    pub(super) fn block(&self, rect: Rect, colour: Color32) {
        self.painter.rect_filled(rect, 0.0, colour);
    }

    /// A filled block with round corners.
    pub(super) fn round_block(&self, rect: Rect, colour: Color32) {
        self.painter.rect_filled(rect, ROUND, colour);
    }

    /// A block that goes on out of sight at its left or right: no round
    /// corners there.
    pub(super) fn cut_block(&self, rect: Rect, (left, right): (bool, bool), colour: Color32) {
        let round = |cut: bool| if cut { 0 } else { ROUND as u8 };
        let corners = CornerRadius {
            nw: round(left),
            sw: round(left),
            ne: round(right),
            se: round(right),
        };
        self.painter.rect_filled(rect, corners, colour);
    }

    /// A value as a bar over `cells`, `fill` of it lit.
    pub(super) fn bar(&self, cells: CellRect, fill: f32) {
        let rect = self.grid.rect(cells).shrink2(vec2(0.0, 5.0));
        self.block(rect, theme::GRID_LINE);
        let lit = vec2(rect.width() * fill.clamp(0.0, 1.0), rect.height());
        self.block(Rect::from_min_size(rect.min, lit), theme::CYAN);
    }

    /// The outline of `rect`, inside it.
    pub(super) fn outline(&self, rect: Rect, width: f32, colour: Color32) {
        let stroke = Stroke::new(width, colour);
        self.painter
            .rect_stroke(rect, ROUND, stroke, StrokeKind::Inside);
    }

    /// A panel with a border through the middle of its outer cells, and its
    /// title in the top one.
    pub(super) fn panel(&self, cells: CellRect, title: &str) {
        let rect = self.grid.rect(cells).shrink2(self.grid.cell / 2.0);
        self.round_block(rect, theme::PANEL);
        self.outline(rect, 1.0, theme::BORDER);
        let title = format!(" {} ", title.trim());
        let room = cells.w.saturating_sub(4);
        let width = u16::try_from(title.chars().count()).unwrap_or(u16::MAX);
        let row = CellRect::new(cells.x + 2, cells.y, width.min(room), 1);
        self.fill(row, theme::PANEL);
        self.line(row, &title, theme::BRIGHT);
    }

    /// A line of text, cut off at the edges of `cells`.
    pub(super) fn line(&self, cells: CellRect, text: &str, colour: Color32) {
        let rect = self.grid.rect(cells);
        self.text(rect, rect.left(), (text, colour));
    }

    /// Text in a colour, from `x` on at the top of `clip` and cut off at its
    /// edges. Returns where it ends.
    pub(super) fn text(&self, clip: Rect, x: f32, (text, colour): (&str, Color32)) -> f32 {
        let pos = pos2(x, clip.top() + LEADING / 2.0);
        let clip = clip.intersect(self.painter.clip_rect());
        self.painter
            .with_clip_rect(clip)
            .text(pos, Align2::LEFT_TOP, text, font(), colour)
            .right()
    }

    /// Pieces of a line, one after another.
    pub(super) fn spans(&self, cells: CellRect, spans: &[(&str, Color32)]) {
        let clip = self.grid.rect(cells);
        let mut x = clip.left();
        for span in spans {
            x = self.text(clip, x, *span);
        }
    }

    /// A line being typed: the text, the cursor and a hint. When it is too
    /// long its start goes out of view, as what was typed last must show.
    pub(super) fn typed(&self, cells: CellRect, text: &str, hint: &str) {
        let clip = self.grid.rect(cells);
        let width = |text: &str| {
            let galley = self
                .painter
                .layout_no_wrap(text.to_owned(), font(), theme::BRIGHT);
            galley.size().x
        };
        let cursor = self.grid.cell.x;
        let hint_width = width(hint);
        let spare = clip.width() - width(text) - cursor - hint_width;
        let rest = Rect::from_min_max(
            clip.min,
            pos2(clip.right() - hint_width - cursor, clip.bottom()),
        );
        let start = clip.left() + spare.min(0.0);
        let end = self.text(rest, start, (text, theme::BRIGHT));
        let block = Rect::from_min_size(pos2(end, clip.top()), vec2(cursor, clip.height()));
        self.block(block.shrink2(vec2(0.0, 2.0)), theme::BRIGHT);
        self.text(clip, block.right(), (hint, theme::DIM));
    }

    /// Wrapped text, `cols` wide, from `at` down. Returns the rows it takes.
    pub(super) fn paragraph(&self, at: CellPos, cols: u16, text: &str) -> u16 {
        let galley = self.wrapped(cols, text);
        let rows = self.rows_of(galley.size().y);
        let rect = self.grid.rect(CellRect::new(at.x, at.y, cols, rows));
        self.painter
            .with_clip_rect(rect.intersect(self.painter.clip_rect()))
            .galley(rect.min, galley, theme::TEXT);
        rows
    }

    /// The rows [`Pen::paragraph`] would take.
    pub(super) fn paragraph_rows(&self, cols: u16, text: &str) -> u16 {
        self.rows_of(self.wrapped(cols, text).size().y)
    }

    fn wrapped(&self, cols: u16, text: &str) -> std::sync::Arc<eframe::egui::Galley> {
        let width = f32::from(cols) * self.grid.cell.x;
        self.painter
            .layout(text.to_owned(), font(), theme::TEXT, width)
    }

    fn rows_of(&self, height: f32) -> u16 {
        // The cast saturates.
        (height / self.grid.cell.y).ceil().max(1.0) as u16
    }
}
