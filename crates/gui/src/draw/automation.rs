//! The automation panel under the tracks: a title, the lane names and the
//! graph in the clips' columns.

use app_core::{AutoGeom, AutomationView, CellRect, LINE_STEPS, ViewSnapshot};
use eframe::egui::{Pos2, Rect, Stroke, Vec2};

use super::arrangement::{Lanes, draw_playhead};
use super::{pen::Pen, theme};

/// Units of a row that heights are given in.
const UNITS: f32 = 256.0;
/// The radius of a point, in points.
const POINT: f32 = 4.0;

pub(super) fn draw(lanes: &Lanes, geom: AutoGeom, view: &ViewSnapshot) {
    let Some(auto) = &lanes.arr.automation else {
        return;
    };
    let pen = lanes.pen;
    draw_title(pen, geom.title(), auto);
    draw_names(pen, geom.lanes(), auto);
    let graph = pen.grid().rect(geom.graph());
    pen.block(graph, theme::BACKGROUND);
    draw_cursor(lanes, graph);
    if let Some(text) = &auto.empty {
        pen.line(geom.graph(), text, theme::TEXT);
    }
    draw_line(lanes, graph, auto);
    draw_points(lanes, geom.graph(), auto);
    draw_playhead(lanes, view, graph);
}

fn draw_title(pen: &Pen, row: CellRect, auto: &AutomationView) {
    let (block, text) = if auto.focused {
        (theme::TAB, theme::YELLOW)
    } else {
        (theme::BAR, theme::TEXT)
    };
    pen.fill(row, block);
    let cells = CellRect::new(row.x + 1, row.y, row.w.saturating_sub(2), 1);
    pen.line(cells, &auto.title, text);
}

fn draw_names(pen: &Pen, area: CellRect, auto: &AutomationView) {
    for (y, lane) in (area.y..area.y + area.h).zip(&auto.lanes) {
        let row = CellRect::new(area.x, y, area.w.saturating_sub(1), 1);
        if lane.selected {
            pen.fill(row, theme::TAB);
        }
        let colour = match (lane.dim, lane.selected) {
            (true, _) => theme::DIM,
            (false, true) => theme::BRIGHT,
            (false, false) => theme::TEXT,
        };
        pen.line(row, &format!(" {}", lane.name), colour);
    }
}

fn draw_cursor(lanes: &Lanes, graph: Rect) {
    let Some(col) = lanes.arr.cursor_col.map(f32::from) else {
        return;
    };
    let column = Rect::from_x_y_ranges(lanes.x(col)..=lanes.x(col + 1.0), graph.y_range());
    lanes.pen.block(column, theme::BAR);
}

fn draw_line(lanes: &Lanes, graph: Rect, auto: &AutomationView) {
    let cell = lanes.pen.grid().cell;
    let points: Vec<Pos2> = (0u16..)
        .zip(&auto.fine_line)
        .map(|(step, down)| {
            let x = lanes.x(f32::from(step) / f32::from(LINE_STEPS));
            Pos2::new(x, graph.top() + f32::from(*down) / UNITS * cell.y)
        })
        .collect();
    let colour = if auto.dim { theme::DIM } else { theme::CYAN };
    lanes.pen.painter().line(points, Stroke::new(1.5, colour));
}

/// A disc where the value moves on to the next point, a square where it stays.
fn draw_points(lanes: &Lanes, graph: CellRect, auto: &AutomationView) {
    let colour = if auto.dim { theme::DIM } else { theme::YELLOW };
    let inside = |p: &&app_core::AutoPointView| p.col < graph.w && p.row < graph.h;
    for point in auto.points.iter().filter(inside) {
        let ticks = (point.tick - lanes.arr.scroll_tick) as f32;
        let x = lanes.x(ticks / lanes.arr.ticks_per_col.max(1) as f32);
        let y = f32::from(graph.y) + f32::from(point.down) / UNITS;
        let centre = Pos2::new(x, lanes.pen.grid().at(0.0, y).y);
        if point.held {
            let square = Rect::from_center_size(centre, Vec2::splat(POINT * 2.0));
            lanes.pen.block(square, colour);
        } else {
            lanes.pen.painter().circle_filled(centre, POINT, colour);
        }
    }
}
