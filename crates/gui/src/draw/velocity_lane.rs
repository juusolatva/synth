//! The velocity lane under the piano roll: a bar per column, as high as the
//! loudest note that starts there.

use app_core::{CellRect, KEY_WIDTH, LaneView};
use eframe::egui::{Rect, Stroke, pos2, vec2};

use super::{pen::Pen, theme};

/// The lane in `area`, whose top row separates it from the roll.
pub(super) fn draw(pen: &Pen, area: CellRect, lane: &LaneView) {
    if area.h == 0 || lane.rows == 0 {
        return;
    }
    let title = CellRect::new(area.x, area.y, KEY_WIDTH.min(area.w), 1);
    let colour = if lane.focused {
        pen.fill(title, theme::TAB);
        theme::YELLOW
    } else {
        theme::DIM
    };
    pen.line(title, " vel", colour);
    let line = pen.grid().rect(CellRect::new(
        title.x + title.w,
        area.y,
        area.w - title.w,
        1,
    ));
    let stroke = Stroke::new(1.0, if lane.focused { colour } else { theme::BORDER });
    let y = line.center().y;
    pen.painter().hline(line.x_range(), y, stroke);

    // The bars stand on the last row, also where not all rows fit.
    let bars = CellRect::new(title.x + title.w, area.y + 1, area.w - title.w, area.h - 1);
    let room = pen.grid().rect(bars);
    let eighth = pen.grid().cell.y / 8.0;
    for (col, eighths) in (0..bars.w).zip(&lane.bars).filter(|(_, e)| **e > 0) {
        let cell = pen.grid().rect(CellRect::new(bars.x + col, bars.y, 1, 1));
        let top = room.bottom() - f32::from(*eighths) * eighth;
        let bar = Rect::from_min_max(
            pos2(cell.left(), top.max(room.top())),
            pos2(cell.right(), room.bottom()),
        );
        let colour = if lane.selected_col == Some(col) {
            theme::YELLOW
        } else {
            theme::CYAN
        };
        pen.block(bar.shrink2(vec2(1.0, 0.0)), colour);
    }
}
