//! The Arrangement: the track headers, a ruler, and the clips with a picture
//! of their notes. The window it shows is app-core's (`ArrangementView`).

use app_core::{
    ArrGeom, ArrangementView, CellRect, ClipView, RulerKind, TRACK_ROWS, TrackRowView, ViewSnapshot,
};
use eframe::egui::{Color32, Rect, Stroke, pos2, vec2};

use super::{automation, pen::Pen, theme};

/// Bit of the dot at (half column, row) in a preview mask, as in braille.
const DOT_BITS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
/// Points from the label's cell to the clip's edge.
const LABEL_INSET: f32 = 4.0;

pub(super) fn draw(pen: &Pen, area: CellRect, view: &ViewSnapshot) {
    let Some(arr) = &view.arrangement else {
        return;
    };
    let title = format!(
        "Arrangement  snap {}  zoom {}/col",
        arr.snap_label, arr.ticks_per_col
    );
    pen.panel(area, &title);
    let mut geom = ArrGeom::new(area);
    if arr.automation.is_some() {
        geom = geom.with_automation();
    }
    let lanes = Lanes::new(pen, &geom, arr);
    draw_loop(&lanes);
    draw_ruler(&lanes);
    for (row, track) in (0..geom.lane_rows()).zip(&arr.tracks) {
        draw_header(pen, geom.header(row), track);
        draw_track(&lanes, row, track);
    }
    draw_cursor(&lanes);
    draw_playhead(&lanes, view, lanes.tracks_rect());
    if let Some(panel) = geom.automation() {
        automation::draw(&lanes, panel, view);
    }
}

/// The time columns on screen.
pub(super) struct Lanes<'a> {
    pub(super) pen: &'a Pen<'a>,
    pub(super) arr: &'a ArrangementView,
    geom: &'a ArrGeom,
    /// Of the clip area; its columns are as wide as the view says.
    cells: CellRect,
}

impl<'a> Lanes<'a> {
    fn new(pen: &'a Pen<'a>, geom: &'a ArrGeom, arr: &'a ArrangementView) -> Self {
        let lanes = geom.lanes();
        Self {
            pen,
            arr,
            geom,
            cells: CellRect {
                w: arr.cols.min(lanes.w),
                ..lanes
            },
        }
    }

    /// The x of a time column, fractions included, kept inside the lanes.
    pub(super) fn x(&self, col: f32) -> f32 {
        let col = col.clamp(0.0, f32::from(self.cells.w));
        self.pen.grid().at(f32::from(self.cells.x) + col, 0.0).x
    }

    /// The rows from `y`, `rows` of them, between two time columns.
    fn span(&self, cols: (f32, f32), y: u16, rows: u16) -> Rect {
        let cell = self.pen.grid().cell.y;
        let top = f32::from(y) * cell;
        Rect::from_min_max(
            pos2(self.x(cols.0), top),
            pos2(self.x(cols.1), top + f32::from(rows) * cell),
        )
    }

    /// The rows of the tracks that are there.
    fn tracks_rect(&self) -> Rect {
        let tracks = u16::try_from(self.arr.tracks.len()).unwrap_or(u16::MAX);
        let rows = tracks.min(self.geom.lane_rows()) * TRACK_ROWS;
        self.span((0.0, f32::from(self.cells.w)), self.cells.y, rows)
    }

    /// The row above the lanes.
    fn ruler(&self, cols: (f32, f32)) -> Rect {
        self.span(cols, self.geom.ruler_row().y, 1)
    }
}

fn draw_loop(lanes: &Lanes) {
    let Some((start, end)) = lanes.arr.loop_cols else {
        return;
    };
    let rect = lanes.ruler((start as f32, end as f32));
    lanes.pen.block(rect, theme::TAB);
    // The two cells that a drag can take.
    let markers = app_core::loop_marker_cols(lanes.arr);
    for col in [markers.start, markers.end].into_iter().flatten() {
        let col = f32::from(col);
        let cell = lanes.ruler((col, col + 1.0));
        lanes
            .pen
            .round_block(cell.shrink2(vec2(1.0, 2.0)), theme::CYAN);
    }
}

/// The bar and beat numbers; one that would touch the number before it is left
/// out, beats before bars.
fn draw_ruler(lanes: &Lanes) {
    let mut taken: Vec<(u16, u16)> = Vec::new();
    for (kind, colour) in [
        (RulerKind::Bar, theme::BRIGHT),
        (RulerKind::Beat, theme::DIM),
    ] {
        for mark in lanes.arr.ruler.iter().filter(|m| m.kind == kind) {
            let width = u16::try_from(mark.label.chars().count()).unwrap_or(u16::MAX);
            let (from, to) = (mark.col, mark.col.saturating_add(width));
            let touches = taken.iter().any(|(a, b)| from <= *b && *a <= to);
            if touches || to > lanes.cells.w {
                continue;
            }
            taken.push((from, to));
            let y = lanes.geom.ruler_row().y;
            let cells = CellRect::new(lanes.cells.x + mark.col, y, width, 1);
            lanes.pen.line(cells, &mark.label, colour);
        }
    }
}

fn draw_header(pen: &Pen, cells: CellRect, track: &TrackRowView) {
    let colour = theme::track(track.colour);
    if track.selected {
        pen.fill(cells, theme::SELECTED_ROW);
    }
    let rect = pen.grid().rect(cells);
    let stripe = Rect::from_min_size(rect.min, vec2(3.0, rect.height()));
    pen.block(stripe.shrink2(vec2(0.0, 1.0)), colour);
    let row = |y: u16| CellRect::new(cells.x + 1, cells.y + y, cells.w.saturating_sub(2), 1);
    let name = format!("{} {}", track.index + 1, track.name);
    pen.line(
        row(0),
        &name,
        if track.selected {
            theme::BRIGHT
        } else {
            colour
        },
    );
    let flag = |on: bool, name: &'static str| if on { name } else { "  " };
    pen.spans(
        row(1),
        &[
            (flag(track.muted, "M "), theme::RED),
            (flag(track.soloed, "S "), theme::YELLOW),
        ],
    );
}

fn draw_track(lanes: &Lanes, row: u16, track: &TrackRowView) {
    let top = lanes.geom.track_top(row);
    let width = f32::from(lanes.cells.w);
    let all = lanes.span((0.0, width), top, TRACK_ROWS);
    if track.selected {
        lanes.pen.block(all, theme::SELECTED_ROW);
    }
    let line = Stroke::new(1.0, theme::GRID_LINE);
    let painter = lanes.pen.painter();
    for mark in lanes.arr.ruler.iter().filter(|m| m.kind == RulerKind::Bar) {
        painter.vline(lanes.x(f32::from(mark.col)), all.y_range(), line);
    }
    painter.hline(all.x_range(), all.bottom(), line);
    for clip in &track.clips {
        draw_clip(lanes, top, clip, theme::track(track.colour));
    }
}

fn draw_clip(lanes: &Lanes, top: u16, clip: &ClipView, colour: Color32) {
    let pen = lanes.pen;
    let colour = if clip.muted { theme::MUTED } else { colour };
    let edge = |eighths: i32| eighths as f32 / 8.0;
    let cols = (edge(clip.start_eighths), edge(clip.end_eighths));
    let rect = lanes.span(cols, top, TRACK_ROWS).shrink2(vec2(0.5, 1.0));
    pen.round_block(rect, colour);
    let inside = rect.shrink2(vec2(LABEL_INSET, 0.0));
    if inside.is_positive() {
        pen.text(inside, inside.left(), (&clip.label, theme::LABEL));
    }
    draw_notes(lanes, (top + 1, rect), clip);
    if clip.selected {
        pen.outline(rect, 2.0, theme::BRIGHT);
    }
}

/// The notes in the lower row of the clip, from the preview's dots: each run
/// of dots in a line is one bar. A dot is coarser than the clip's edges, so the
/// bars are cut off at its `block`.
fn draw_notes(lanes: &Lanes, (y, block): (u16, Rect), clip: &ClipView) {
    let first = clip.start_eighths / 8;
    let row = lanes.span((0.0, 1.0), y, 1).shrink2(vec2(0.0, 2.0));
    let height = row.height() / 4.0;
    for (line, top) in (0..4u8).map(|line| (line, row.top() + f32::from(line) * height)) {
        for (from, to) in runs(&clip.preview, usize::from(line)) {
            let x = |dot: usize| lanes.x(first as f32 + dot as f32 / 2.0);
            let bar = Rect::from_min_max(pos2(x(from), top), pos2(x(to) - 1.0, top + height - 1.0));
            let bar = bar.intersect(block);
            if bar.is_positive() {
                lanes.pen.block(bar, theme::LABEL);
            }
        }
    }
}

/// The runs of lit dots of row `line`, in half columns, the end exclusive.
fn runs(masks: &[u8], line: usize) -> Vec<(usize, usize)> {
    let lit = masks
        .iter()
        .flat_map(|mask| DOT_BITS.map(|side| mask & side[line] != 0));
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (dot, _) in lit.enumerate().filter(|(_, lit)| *lit) {
        match runs.last_mut() {
            Some((_, end)) if *end == dot => *end += 1,
            _ => runs.push((dot, dot + 1)),
        }
    }
    runs
}

/// The cursor's column on the cursor's track.
fn draw_cursor(lanes: &Lanes) {
    let arr = lanes.arr;
    let row = arr
        .cursor_row
        .checked_sub(arr.row_top)
        .and_then(|row| u16::try_from(row).ok())
        .filter(|row| *row < lanes.geom.lane_rows());
    let (Some(col), Some(row)) = (arr.cursor_col, row) else {
        return;
    };
    let col = f32::from(col);
    let rect = lanes.span((col, col + 1.0), lanes.geom.track_top(row), TRACK_ROWS);
    lanes.pen.block(rect, theme::BRIGHT.gamma_multiply(0.35));
    lanes.pen.outline(rect, 1.5, theme::BRIGHT);
}

/// The playhead where it is, not at the column it is in.
pub(super) fn draw_playhead(lanes: &Lanes, view: &ViewSnapshot, over: Rect) {
    let arr = lanes.arr;
    if arr.playhead_col.is_none() {
        return;
    }
    let ticks = view.transport.playhead_tick - arr.scroll_tick;
    let col = ticks as f64 / arr.ticks_per_col.max(1) as f64;
    let stroke = Stroke::new(1.5, theme::RED);
    let painter = lanes.pen.painter();
    painter.vline(lanes.x(col as f32), over.y_range(), stroke);
}

#[cfg(test)]
mod tests {
    use super::runs;

    #[test]
    fn dots_in_a_line_are_one_bar() {
        // The top row: dots 0, 1, 2 and 5 of three cells.
        let masks = [0x01 | 0x08, 0x01, 0x08];
        assert_eq!(runs(&masks, 0), [(0, 3), (5, 6)]);
        assert_eq!(runs(&masks, 1), []);
        assert_eq!(runs(&[0x80], 3), [(1, 2)]);
    }
}
