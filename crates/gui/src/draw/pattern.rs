//! The Pattern screen: the piano roll, or the drum grid of a drum track, and
//! the velocity lane under it. The window it shows is app-core's (`RollView`);
//! notes and the playhead lie at their own times, not at whole columns.

use app_core::{
    CellRect, KEY_WIDTH, RollGeom, RollNote, RollRow, RollView, RulerKind, ViewSnapshot,
};
use eframe::egui::{Color32, Rect, Stroke, pos2, vec2};

use super::{pen::Pen, ruler, theme, velocity_lane};

/// The narrowest a note is drawn, in points.
const MIN_NOTE: f32 = 3.0;

pub(super) fn draw(pen: &Pen, area: CellRect, view: &ViewSnapshot) {
    let roll = &view.roll;
    let Some(name) = &roll.pattern_name else {
        pen.panel(area, "Pattern");
        let row = CellRect::new(area.x + 2, area.y + 2, area.w.saturating_sub(4), 1);
        pen.line(row, "This song has no pattern.", theme::TEXT);
        return;
    };
    pen.panel(area, &title(name, roll));
    let geom = RollGeom::new(area, roll.lane.rows);
    let grid = Grid::new(pen, geom.grid(), roll);
    let ruler = CellRect {
        w: grid.cells.w,
        ..geom.ruler_row()
    };
    ruler::draw(pen, ruler, &roll.ruler);
    for (row, y) in roll.row_list.iter().zip(0..grid.cells.h) {
        grid.key(
            row,
            CellRect::new(geom.keys().x, geom.keys().y + y, KEY_WIDTH, 1),
        );
        grid.row(row, y);
    }
    grid.time_lines();
    grid.after_end();
    grid.selection();
    for note in &roll.notes {
        grid.note(note);
    }
    grid.playhead();
    grid.cursor();
    velocity_lane::draw(pen, geom.lane_area(), &roll.lane);
}

/// The panel's title; the drum grid's also warns about what will not sound.
fn title(name: &str, roll: &RollView) -> String {
    let Some(drum) = roll.drum else {
        return format!(
            "{name}  {} ticks  snap {}  zoom {}/col",
            roll.length_ticks, roll.snap_label, roll.ticks_per_col
        );
    };
    let mut title = format!("{name}  drums  step {}", roll.snap_label);
    if drum.no_clip {
        title.push_str("  no clip on this track");
    }
    match drum.outside {
        0 => {}
        1 => title.push_str("  1 note outside the kit"),
        n => title.push_str(&format!("  {n} notes outside the kit")),
    }
    title
}

const fn is_black_key(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

/// The time columns and pitch rows on screen.
struct Grid<'a> {
    pen: &'a Pen<'a>,
    roll: &'a RollView,
    /// As many cells as the view fills.
    cells: CellRect,
}

impl<'a> Grid<'a> {
    fn new(pen: &'a Pen<'a>, room: CellRect, roll: &'a RollView) -> Self {
        let rows = u16::try_from(roll.row_list.len()).unwrap_or(u16::MAX);
        let cells = CellRect {
            w: roll.cols.min(room.w),
            h: rows.min(room.h),
            ..room
        };
        Self { pen, roll, cells }
    }

    /// Where `tick` lies in columns. In the drum grid everything lies on whole
    /// columns, as the hits do.
    fn col(&self, tick: i64) -> f32 {
        let col = (tick - self.roll.scroll_tick) as f64 / self.roll.ticks_per_col.max(1) as f64;
        if self.roll.drum.is_some() {
            col.floor() as f32
        } else {
            col as f32
        }
    }

    /// The x of a column, fractions included, kept inside the grid.
    fn x(&self, col: f32) -> f32 {
        let col = col.clamp(0.0, f32::from(self.cells.w));
        self.pen.grid().at(f32::from(self.cells.x) + col, 0.0).x
    }

    /// The rows `rows` (the end exclusive) between two columns.
    fn span(&self, cols: (f32, f32), rows: (u16, u16)) -> Rect {
        let y = |row: u16| {
            let row = self.cells.y + row.min(self.cells.h);
            self.pen.grid().at(0.0, f32::from(row)).y
        };
        Rect::from_min_max(
            pos2(self.x(cols.0), y(rows.0)),
            pos2(self.x(cols.1), y(rows.1)),
        )
    }

    fn all(&self) -> Rect {
        self.span((0.0, f32::from(self.cells.w)), (0, self.cells.h))
    }

    /// The row of `pitch`, if it is shown.
    fn row_of(&self, pitch: u8) -> Option<u16> {
        let row = self.roll.row_list.iter().position(|r| r.pitch == pitch)?;
        u16::try_from(row).ok().filter(|row| *row < self.cells.h)
    }

    /// The drum grid has no black keys.
    fn is_black(&self, row: &RollRow) -> bool {
        self.roll.drum.is_none() && is_black_key(row.pitch)
    }

    /// The piano key, or the pad's name, at the left of a row.
    fn key(&self, row: &RollRow, cells: CellRect) {
        let (block, text) = if row.pitch == self.roll.cursor.pitch {
            (theme::TAB, theme::BRIGHT)
        } else if self.roll.drum.is_some() {
            (theme::BAR, theme::TEXT)
        } else if self.is_black(row) {
            (theme::BLACK_KEY, theme::TEXT)
        } else {
            (theme::WHITE_KEY, theme::LABEL)
        };
        let key = self.pen.grid().rect(cells);
        self.pen.block(key.shrink2(vec2(0.0, 0.5)), block);
        let text = if row.muted { theme::MUTED } else { text };
        self.pen.line(cells, &row.label, text);
    }

    fn row(&self, row: &RollRow, y: u16) {
        let rect = self.span((0.0, f32::from(self.cells.w)), (y, y + 1));
        if self.is_black(row) {
            self.pen.block(rect, theme::BLACK_ROW);
        }
        let line = Stroke::new(1.0, theme::BAR);
        let painter = self.pen.painter();
        painter.hline(rect.x_range(), rect.bottom(), line);
    }

    /// The lines of the snap grid, the beats and the bars.
    fn time_lines(&self) {
        for tick in self.snap_ticks() {
            self.time_line(self.col(tick), theme::BAR);
        }
        for mark in &self.roll.ruler {
            let colour = match mark.kind {
                RulerKind::Bar => theme::DIM,
                RulerKind::Beat => theme::BORDER,
            };
            self.time_line(f32::from(mark.col), colour);
        }
    }

    /// The steps of the snap grid on screen, before the pattern's end. Steps
    /// closer than a column would only be noise and are left out, but the drum
    /// grid then has a line in each column, as a hit can go into any.
    fn snap_ticks(&self) -> impl Iterator<Item = i64> + use<> {
        let roll = self.roll;
        let (from, column) = (roll.scroll_tick, roll.ticks_per_col.max(1));
        let shown = i64::from(self.cells.w) * column;
        let drums = roll.drum.is_some();
        let end = if drums || roll.snap_ticks >= column {
            (from + shown).min(roll.length_ticks)
        } else {
            from
        };
        let step = roll.snap_ticks.max(column);
        let first = from.div_euclid(step) * step;
        (first..end)
            .step_by(usize::try_from(step).unwrap_or(usize::MAX))
            .filter(move |tick| *tick >= from)
    }

    fn time_line(&self, col: f32, colour: Color32) {
        let stroke = Stroke::new(1.0, colour);
        let painter = self.pen.painter();
        painter.vline(self.x(col), self.all().y_range(), stroke);
    }

    /// The column where the pattern ends, if that is on screen. A column of the
    /// drum grid belongs to it whole, as it can be pressed.
    fn end(&self) -> Option<f32> {
        let end = self.roll.end_col?;
        Some(if self.roll.drum.is_some() {
            f32::from(end)
        } else {
            self.col(self.roll.length_ticks)
        })
    }

    /// What lies after the pattern's end is not part of it.
    fn after_end(&self) {
        let Some(from) = self.end() else {
            return;
        };
        let rect = self.span((from, f32::from(self.cells.w)), (0, self.cells.h));
        self.pen.block(rect, theme::BACKGROUND);
        self.time_line(from, theme::DIM);
    }

    fn selection(&self) {
        let Some(selection) = self.roll.selection else {
            return;
        };
        let inside =
            |row: &&RollRow| (selection.pitch_lo..=selection.pitch_hi).contains(&row.pitch);
        let mut rows = self.roll.row_list.iter().filter(inside);
        let Some(top) = rows.next().and_then(|row| self.row_of(row.pitch)) else {
            return;
        };
        let more = u16::try_from(rows.count()).unwrap_or(u16::MAX);
        let end = f32::from(selection.col_end).min(self.end().unwrap_or(f32::INFINITY));
        let cols = (f32::from(selection.col_start), end);
        let rect = self.span(cols, (top, top.saturating_add(more).saturating_add(1)));
        self.pen.block(rect, theme::TAB.gamma_multiply(0.6));
        self.pen.outline(rect, 1.0, theme::CYAN);
    }

    fn note(&self, note: &RollNote) {
        let row = u16::from(note.row);
        if row >= self.cells.h {
            return;
        }
        let cols = if self.roll.drum.is_some() {
            let col = f32::from(note.col);
            (col, col + f32::from(note.width_cols))
        } else {
            (self.col(note.start_ticks), self.col(note.end_ticks))
        };
        let mut rect = self.span(cols, (row, row + 1)).shrink2(vec2(0.5, 1.5));
        if rect.width() < MIN_NOTE {
            // Kept inside the columns that take its clicks.
            let right = self.x(f32::from(note.col + note.width_cols));
            let left = rect.left().min(right - MIN_NOTE);
            rect = Rect::from_min_size(pos2(left, rect.top()), vec2(MIN_NOTE, rect.height()));
        }
        let colour = if note.selected {
            theme::YELLOW
        } else {
            theme::velocity(note.velocity)
        };
        self.pen
            .cut_block(rect, (note.cut_left, note.cut_right), colour);
    }

    fn playhead(&self) {
        if let Some(tick) = self.roll.playhead_tick {
            let stroke = Stroke::new(1.5, theme::RED);
            // Not on whole columns, also over drums.
            let ticks = (tick - self.roll.scroll_tick) as f64;
            let col = ticks / self.roll.ticks_per_col.max(1) as f64;
            let painter = self.pen.painter();
            painter.vline(self.x(col as f32), self.all().y_range(), stroke);
        }
    }

    /// An outline, so that a note under it shows.
    fn cursor(&self) {
        let cursor = self.roll.cursor;
        let (Some(col), Some(row)) = (cursor.col, self.row_of(cursor.pitch)) else {
            return;
        };
        let cols = (f32::from(col), f32::from(col + cursor.width_cols));
        let rect = self.span(cols, (row, row + 1));
        self.pen.block(rect, theme::BRIGHT.gamma_multiply(0.2));
        self.pen.outline(rect, 1.5, theme::BRIGHT);
    }
}

#[cfg(test)]
mod tests {
    use super::is_black_key;

    #[test]
    fn black_keys_are_found_by_pitch_class() {
        let black: Vec<u8> = (60..72).filter(|p| is_black_key(*p)).collect();
        assert_eq!(black, [61, 63, 66, 68, 70]);
    }
}
