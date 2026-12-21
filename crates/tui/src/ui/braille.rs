//! A dot canvas on the 2x4 braille grid (U+2800 plus one bit per dot): each
//! terminal cell holds 2 dots across and 4 down.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

/// Bit of the dot at (column 0..2, row 0..4) inside a braille cell.
const DOT_BITS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
const BRAILLE_BASE: u32 = 0x2800;

/// A canvas of `w_cells` x `h_cells` cells, `2 * w_cells` x `4 * h_cells` dots,
/// origin at the top left. Dots outside the canvas are dropped.
#[derive(Debug, Clone)]
pub struct Plot {
    w_cells: u16,
    h_cells: u16,
    cells: Vec<u8>,
}

impl Plot {
    pub fn new(w_cells: u16, h_cells: u16) -> Self {
        Self {
            w_cells,
            h_cells,
            cells: vec![0; usize::from(w_cells) * usize::from(h_cells)],
        }
    }

    /// Width in dots.
    pub fn dots_wide(&self) -> i32 {
        i32::from(self.w_cells) * 2
    }

    /// Height in dots.
    pub fn dots_high(&self) -> i32 {
        i32::from(self.h_cells) * 4
    }

    /// Lights the dot at (`x`, `y`); outside the canvas it does nothing.
    pub fn set(&mut self, x: i32, y: i32) {
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
            return;
        };
        let (cx, cy) = (x / 2, y / 4);
        if cx >= usize::from(self.w_cells) || cy >= usize::from(self.h_cells) {
            return;
        }
        let bit = DOT_BITS[x % 2][y % 4];
        self.cells[cy * usize::from(self.w_cells) + cx] |= bit;
    }

    /// Lights a straight line between two dots (Bresenham), ends included.
    pub fn line(&mut self, from: (i32, i32), to: (i32, i32)) {
        let (mut x, mut y) = from;
        let (dx, dy) = ((to.0 - x).abs(), -(to.1 - y).abs());
        let (sx, sy) = ((to.0 - x).signum(), (to.1 - y).signum());
        let mut err = dx + dy;
        loop {
            self.set(x, y);
            if (x, y) == to {
                return;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    /// Draws the lit cells into `area` (clipped to it and to the buffer) in
    /// `style`. Dots join those of a braille glyph already there; empty cells
    /// leave the buffer alone, so plots can be layered.
    pub fn render(&self, buf: &mut Buffer, area: Rect, style: Style) {
        let area = area.intersection(buf.area);
        for cy in 0..self.h_cells.min(area.height) {
            for cx in 0..self.w_cells.min(area.width) {
                let bits =
                    self.cells[usize::from(cy) * usize::from(self.w_cells) + usize::from(cx)];
                if bits == 0 {
                    continue;
                }
                let cell = &mut buf[(area.x + cx, area.y + cy)];
                let old = cell
                    .symbol()
                    .chars()
                    .next()
                    .and_then(|c| u32::from(c).checked_sub(BRAILLE_BASE))
                    .filter(|v| *v < 0x100)
                    .unwrap_or(0);
                let glyph = char::from_u32(BRAILLE_BASE + (old | u32::from(bits)));
                cell.set_char(glyph.unwrap_or(' '));
                cell.set_style(style);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendered(plot: &Plot, w: u16, h: u16) -> Buffer {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        plot.render(&mut buf, area, Style::new());
        buf
    }

    fn glyph(buf: &Buffer, x: u16, y: u16) -> char {
        buf[(x, y)].symbol().chars().next().unwrap()
    }

    #[test]
    fn braille_single_dots() {
        for (x, y, bit) in [(0, 0, 0x01), (0, 1, 0x02), (0, 2, 0x04), (0, 3, 0x40)]
            .into_iter()
            .chain([(1, 0, 0x08), (1, 1, 0x10), (1, 2, 0x20), (1, 3, 0x80)])
        {
            let mut p = Plot::new(2, 2);
            p.set(x, y);
            let buf = rendered(&p, 2, 2);
            assert_eq!(glyph(&buf, 0, 0), char::from_u32(0x2800 + bit).unwrap());
            assert_eq!(glyph(&buf, 1, 0), ' ');
        }
        let mut p = Plot::new(2, 2);
        p.set(3, 7);
        assert_eq!(glyph(&rendered(&p, 2, 2), 1, 1), '\u{2880}');
    }

    #[test]
    fn braille_diagonal() {
        let mut p = Plot::new(4, 4);
        p.line((0, 0), (7, 15));
        let buf = rendered(&p, 4, 4);
        for cy in 0..4 {
            let lit = (0..4).filter(|cx| glyph(&buf, *cx, cy) != ' ').count();
            assert!(lit >= 1, "row {cy} has a dot");
        }
        assert_ne!(glyph(&buf, 0, 0), ' ');
        assert_ne!(glyph(&buf, 3, 3), ' ');
        assert_eq!(glyph(&buf, 3, 0), ' ');
        assert_eq!(glyph(&buf, 0, 3), ' ');
    }

    #[test]
    fn braille_full_cell() {
        let mut p = Plot::new(1, 1);
        for y in 0..4 {
            p.line((0, y), (1, y));
        }
        assert_eq!(glyph(&rendered(&p, 1, 1), 0, 0), '\u{28ff}');
    }

    #[test]
    fn braille_clips_outside_area() {
        let mut p = Plot::new(2, 2);
        for (x, y) in [(-1, 0), (0, -1), (4, 0), (0, 8), (i32::MAX, i32::MIN)] {
            p.set(x, y);
        }
        p.line((-10, -10), (-5, -5));
        assert_eq!(p.cells, vec![0; 4]);
        // A canvas wider than the area is cut at the area; no panic.
        let mut wide = Plot::new(4, 1);
        wide.set(7, 0);
        let buf = rendered(&wide, 2, 1);
        assert_eq!(glyph(&buf, 1, 0), ' ');
    }

    #[test]
    fn layered_plots_join_dots() {
        let (mut a, mut b) = (Plot::new(1, 1), Plot::new(1, 1));
        a.set(0, 0);
        b.set(1, 3);
        let area = Rect::new(0, 0, 1, 1);
        let mut buf = Buffer::empty(area);
        a.render(&mut buf, area, Style::new());
        b.render(&mut buf, area, Style::new());
        assert_eq!(glyph(&buf, 0, 0), '\u{2881}');
    }
}
