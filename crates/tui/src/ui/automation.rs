//! The automation panel under the Arrangement's tracks: a title row, the lane
//! names under the track headers and the graph under the clips. It draws what
//! `AutomationView` describes.

use app_core::{ArrangementView, AutoGeom, AutomationView};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use super::braille::Plot;
use super::rect_of;

/// The line that separates the panel from the tracks.
const RULE: &str = "\u{2500}";
/// A point that moves in a line to the next one, and one that holds.
const POINT: &str = "\u{25cf}";
const HELD_POINT: &str = "\u{25a0}";

pub fn draw(buf: &mut Buffer, geom: AutoGeom, arr: &ArrangementView) {
    let Some(view) = &arr.automation else {
        return;
    };
    draw_title(buf, geom, view);
    draw_names(buf, geom, view);
    draw_graph(buf, geom, view);
    mark_columns(buf, geom, arr);
}

fn draw_title(buf: &mut Buffer, geom: AutoGeom, view: &AutomationView) {
    let row = rect_of(geom.title());
    for x in row.left()..row.right() {
        buf[(x, row.y)]
            .set_symbol(RULE)
            .set_style(Style::new().fg(Color::DarkGray));
    }
    // Marked like the velocity lane while it has the keys.
    let style = if view.focused {
        Style::new()
            .fg(Color::Yellow)
            .add_modifier(Modifier::REVERSED | Modifier::BOLD)
    } else {
        Style::new()
    };
    let width = usize::from(row.width.saturating_sub(1));
    let title = format!(" {} ", view.title);
    buf.set_stringn(row.x + 1, row.y, title, width, style);
}

fn draw_names(buf: &mut Buffer, geom: AutoGeom, view: &AutomationView) {
    let area = rect_of(geom.lanes());
    let width = usize::from(area.width.saturating_sub(1));
    for (y, lane) in (area.top()..area.bottom()).zip(&view.lanes) {
        let marker = if lane.selected { '>' } else { ' ' };
        let mut style = Style::new();
        if lane.dim {
            style = style.fg(Color::DarkGray);
        }
        if lane.selected {
            style = style.add_modifier(Modifier::BOLD);
        }
        let name = format!("{marker}{}", lane.name);
        buf.set_stringn(area.x, y, name, width, style);
    }
}

/// The line in braille with the points over it, or why there is none.
fn draw_graph(buf: &mut Buffer, geom: AutoGeom, view: &AutomationView) {
    let area = rect_of(geom.graph());
    if let Some(text) = &view.empty {
        let width = usize::from(area.width);
        buf.set_stringn(area.x, area.y, text, width, Style::new().fg(Color::Gray));
        return;
    }
    let colour = if view.dim {
        Color::DarkGray
    } else {
        Color::Cyan
    };
    let mut plot = Plot::new(area.width, area.height);
    let dots: Vec<(i32, i32)> = (0..).zip(view.line.iter().map(|y| i32::from(*y))).collect();
    for pair in dots.windows(2) {
        plot.line(pair[0], pair[1]);
    }
    plot.render(buf, area, Style::new().fg(colour));
    let point_colour = if view.dim { colour } else { Color::Yellow };
    draw_points(buf, area, view, Style::new().fg(point_colour));
}

/// The points in view, over the line.
fn draw_points(buf: &mut Buffer, area: Rect, view: &AutomationView, style: Style) {
    let inside = view
        .points
        .iter()
        .filter(|p| p.col < area.width && p.row < area.height);
    for point in inside {
        let glyph = if point.held { HELD_POINT } else { POINT };
        buf[(area.x + point.col, area.y + point.row)]
            .set_symbol(glyph)
            .set_style(style);
    }
}

/// The playhead and the cursor as columns of reverse video, as in the clips.
fn mark_columns(buf: &mut Buffer, geom: AutoGeom, arr: &ArrangementView) {
    let area = rect_of(geom.graph());
    let marks = [
        (arr.playhead_col, Modifier::REVERSED),
        (arr.cursor_col, Modifier::REVERSED | Modifier::BOLD),
    ];
    for (col, modifier) in marks {
        let Some(col) = col.filter(|c| *c < arr.cols.min(area.width)) else {
            continue;
        };
        for y in area.top()..area.bottom() {
            buf[(area.x + col, y)].modifier.insert(modifier);
        }
    }
}
