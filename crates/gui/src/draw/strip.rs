//! One Mixer strip, at the cells that `MixerLayout` gives.

use app_core::{
    Area, CellRect, InsertSlotView, MeterView, MixerLayout, PanThumb, SendView, StripKind,
    StripView, fader_cap_row,
};
use eframe::egui::{Color32, Rangef, Rect, Stroke, pos2, vec2};

use super::{pen::Pen, theme};

/// The first column of a send's level bar.
const SEND_BAR: u16 = 7;
/// Eighths of a cell, the unit of the meters.
const EIGHTHS: f32 = 8.0;
/// The height of a fader cap and the radius of a pan thumb, in points. They are
/// smaller than a cell, so that all of them is in the cell that takes them.
pub(super) const CAP: f32 = 8.0;
pub(super) const THUMB: f32 = 3.0;
/// The column of an automated fader's mark, after its value.
const FADER_MARK: u16 = 5;

/// How the letter of a switch is drawn.
enum Flag {
    /// On a block of this colour.
    Lit(Color32),
    Off,
    /// It does nothing on this strip.
    Disabled,
}

/// A strip being drawn.
struct Strip<'a> {
    pen: &'a Pen<'a>,
    cells: CellRect,
    view: &'a StripView,
    layout: &'a MixerLayout,
}

pub(super) fn draw(pen: &Pen, cells: CellRect, view: &StripView, layout: &MixerLayout) {
    let strip = Strip {
        pen,
        cells,
        view,
        layout,
    };
    if view.selected {
        pen.fill(cells, theme::SELECTED_ROW);
    }
    strip.name();
    strip.flags();
    if view.kind != StripKind::Master {
        strip.pan();
    }
    strip.levels();
    strip.inserts();
    strip.sends();
    strip.empty_focus();
    strip.meters();
    strip.fader();
}

impl Strip<'_> {
    /// `width` cells at an offset, cut off at the strip's right edge.
    fn at(&self, col: u16, row: u16, width: u16) -> CellRect {
        let width = width.min(self.cells.w.saturating_sub(col));
        CellRect::new(self.cells.x + col, self.cells.y + row, width, 1)
    }

    fn row(&self, row: u16) -> CellRect {
        self.at(0, row, self.cells.w)
    }

    /// Text that ends at the strip's right edge.
    fn right(&self, row: u16, text: &str, colour: Color32) {
        let width = u16::try_from(text.chars().count()).unwrap_or(u16::MAX);
        let col = self.cells.w.saturating_sub(width);
        self.pen.line(self.at(col, row, width), text, colour);
    }

    fn name(&self) {
        let row = self.row(self.layout.rows.name);
        let colour = theme::track(self.view.colour);
        let text = format!("{} {}", self.view.label, self.view.name);
        if self.view.selected {
            self.pen.fill(row, colour);
            self.pen.line(row, &text, theme::LABEL);
        } else {
            self.pen.line(row, &text, colour);
        }
    }

    fn flags(&self) {
        let (view, cells) = (self.view, self.layout.flag_cells);
        if view.kind != StripKind::Master {
            let on = |on: bool, colour| if on { Flag::Lit(colour) } else { Flag::Off };
            self.flag(cells.mute, "M", on(view.muted, theme::RED));
            let solo = if view.solo_disabled {
                Flag::Disabled
            } else {
                on(view.soloed, theme::YELLOW)
            };
            self.flag(cells.solo, "S", solo);
        }
        if view.key_only {
            self.flag(cells.key_only, "K", Flag::Lit(theme::CYAN));
        }
    }

    fn flag(&self, col: u8, letter: &str, flag: Flag) {
        let cell = self.at(u16::from(col), self.layout.rows.flags, 1);
        let ink = match flag {
            Flag::Lit(colour) => {
                let block = self.pen.grid().rect(cell).expand2(vec2(3.0, -1.0));
                self.pen.round_block(block, colour);
                theme::LABEL
            }
            Flag::Off => theme::TEXT,
            Flag::Disabled => theme::DIM,
        };
        self.pen.line(cell, letter, ink);
    }

    /// A line with a tick at the centre and a thumb where the pan is.
    fn pan(&self) {
        let (first, last) = self.layout.pan_cols;
        let width = u16::from(last - first) + 1;
        let rect = self
            .pen
            .grid()
            .rect(self.at(u16::from(first), self.layout.rows.pan, width));
        // From the middle of the first cell to the middle of the last.
        let line = rect.shrink2(vec2(self.pen.grid().cell.x / 2.0, 0.0));
        let y = rect.center().y;
        let painter = self.pen.painter();
        painter.hline(line.x_range(), y, Stroke::new(2.0, theme::BORDER));
        let tick = y - 4.0..=y + 4.0;
        painter.vline(line.center().x, tick, Stroke::new(1.0, theme::DIM));
        let x = line.center().x + self.view.pan.clamp(-1.0, 1.0) * line.width() / 2.0;
        let thumb = u16::from(first) + u16::from(PanThumb::of(self.view.pan).0);
        let cell = self
            .pen
            .grid()
            .rect(self.at(thumb, self.layout.rows.pan, 1));
        let x = within(Rangef::point(x).expand(THUMB), cell.x_range());
        painter.circle_filled(pos2(x, y), THUMB, theme::BRIGHT);
        debug_assert_eq!(width, u16::from(PanThumb::LAST) + 1);
    }

    /// The fader's level at the left, the pan at the right, each with the `A`
    /// of a lane beside it.
    fn levels(&self) {
        let (view, row) = (self.view, self.layout.rows.db);
        if view.focus == Some(Area::Level) {
            self.pen.fill(self.row(row), theme::TAB);
        }
        let colour = if view.fader_over {
            theme::RED
        } else {
            theme::BRIGHT
        };
        self.pen.line(self.row(row), &view.fader_text, colour);
        self.right(row, &view.pan_text, theme::TEXT);
        // As in the terminal: a blank before the pan where there is room.
        let width = u16::try_from(view.pan_text.chars().count()).unwrap_or(0);
        let pan_mark = self.cells.w.saturating_sub(width + 2).max(FADER_MARK + 1);
        for (mark, col) in [(view.fader_mark, FADER_MARK), (view.pan_mark, pan_mark)] {
            if let Some(mark) = mark {
                self.pen.line(self.at(col, row, 1), "A", theme::mark(mark));
            }
        }
    }

    fn inserts(&self) {
        let rows = &self.layout.rows;
        for (y, slot) in (rows.insert_first..rows.send_first).zip(&self.view.inserts) {
            if slot.selected {
                self.pen.fill(self.row(y), theme::TAB);
            }
            let colour = if slot.bypassed {
                theme::DIM
            } else {
                theme::TEXT
            };
            self.pen.line(self.row(y), &insert_text(slot), colour);
        }
        let shown = u16::try_from(self.view.inserts.len()).unwrap_or(u16::MAX);
        for y in rows.insert_first.saturating_add(shown)..rows.send_first {
            self.pen.line(self.at(0, y, 1), "\u{b7}", theme::DIM);
        }
        self.more(rows.send_first - 1, self.view.insert_more);
    }

    fn sends(&self) {
        let rows = &self.layout.rows;
        for (y, send) in (rows.send_first..rows.meter_top).zip(&self.view.sends) {
            self.send(y, send);
        }
        self.more(rows.meter_top - 1, self.view.send_more);
    }

    /// The return's name, underlined when it is sent to before the fader, the
    /// level and its bar.
    fn send(&self, row: u16, send: &SendView) {
        let pen = self.pen;
        if send.selected {
            pen.fill(self.row(row), theme::TAB);
        }
        let name = self.at(0, row, 3);
        pen.line(name, &send.name, theme::TEXT);
        if send.pre {
            let rect = pen.grid().rect(name);
            let line = Stroke::new(1.0, theme::TEXT);
            let y = rect.bottom() - 1.5;
            pen.painter().hline(rect.x_range(), y, line);
        }
        pen.line(self.at(3, row, 4), &send.level_text, theme::TEXT);
        let mut width = self.cells.w.saturating_sub(SEND_BAR);
        if let Some(mark) = send.mark {
            width = width.saturating_sub(1);
            pen.line(self.at(SEND_BAR + width, row, 1), "A", theme::mark(mark));
        }
        pen.bar(self.at(SEND_BAR, row, width), send.fill);
    }

    /// The `+2` of slots that are not shown, over the end of the last one.
    fn more(&self, row: u16, more: u8) {
        if more > 0 {
            let text = format!("+{}", more.min(9));
            self.pen
                .fill(self.at(self.cells.w - 2, row, 2), theme::PANEL);
            self.right(row, &text, theme::YELLOW);
        }
    }

    /// Shows where the keys are when the area has no slot to mark.
    fn empty_focus(&self) {
        let (view, rows) = (self.view, &self.layout.rows);
        let (row, text) = match view.focus {
            Some(Area::Inserts) if view.inserts.is_empty() => (rows.insert_first, "+ insert"),
            Some(Area::Sends) if view.sends.is_empty() => (rows.send_first, "+ send"),
            _ => return,
        };
        self.pen.fill(self.row(row), theme::TAB);
        self.pen.line(self.row(row), text, theme::BRIGHT);
    }

    /// The bars' column `col`, under the row of the clip lights.
    fn column(&self, col: u8) -> Rect {
        let top = self.at(u16::from(col), self.layout.rows.meter_top + 1, 1);
        let rows = u16::from(self.view.meter.rows);
        self.pen.grid().rect(CellRect { h: rows, ..top })
    }

    fn meters(&self) {
        let meter = &self.view.meter;
        let (left, right) = self.layout.meter_cols;
        for (channel, col) in [left, right].into_iter().enumerate() {
            let bar = self.column(col).shrink2(vec2(0.5, 0.0));
            self.pen.block(bar, theme::BACKGROUND);
            self.meter_bar(bar, meter.fill_eighths[channel]);
            self.hold(bar, meter.hold_eighth[channel]);
            if meter.clipped {
                let light = Rect::from_min_size(bar.min - vec2(0.0, 7.0), vec2(bar.width(), 5.0));
                self.pen.block(light, theme::RED);
            }
        }
        // Gain reduction, from the top down.
        let gr = self.column(self.layout.gr_col).shrink2(vec2(1.0, 0.0));
        let depth = (self.eighths(meter.gr_eighths)).min(gr.height());
        let reduced = Rect::from_min_size(gr.min, vec2(gr.width(), depth));
        self.pen.block(reduced, theme::RED);
    }

    /// Eighths of a cell in points.
    fn eighths(&self, eighths: u16) -> f32 {
        f32::from(eighths) / EIGHTHS * self.pen.grid().cell.y
    }

    /// A bar from the bottom: green, then yellow, then red.
    fn meter_bar(&self, bar: Rect, fill: u16) {
        let meter = &self.view.meter;
        for (from, to) in [
            (0, meter.yellow_from),
            (meter.yellow_from, meter.red_from),
            (meter.red_from, u16::MAX),
        ] {
            let to = to.min(fill);
            if from < to {
                let band = Rect::from_x_y_ranges(
                    bar.x_range(),
                    bar.bottom() - self.eighths(to)..=bar.bottom() - self.eighths(from),
                );
                self.pen.block(band, band_colour(meter, from));
            }
        }
    }

    /// A line at the held peak.
    fn hold(&self, bar: Rect, hold: u16) {
        if hold > 0 {
            let y = bar.bottom() - self.eighths(hold) + 1.0;
            let stroke = Stroke::new(2.0, band_colour(&self.view.meter, hold - 1));
            self.pen.painter().hline(bar.x_range(), y, stroke);
        }
    }

    /// The fader on the meters' scale, so its cap lies beside the same level.
    fn fader(&self) {
        let column = self.column(self.layout.fader_col);
        let x = column.center().x;
        let y = |fill: f32| column.bottom() - fill.clamp(0.0, 1.0) * column.height();
        let painter = self.pen.painter();
        painter.vline(x, column.y_range(), Stroke::new(2.0, theme::BORDER));
        let zero = Stroke::new(1.0, theme::DIM);
        painter.hline(column.x_range(), y(self.view.zero_db_fill), zero);
        let colour = if self.view.fader_over {
            theme::RED
        } else {
            theme::BRIGHT
        };
        let fill = self.view.fader_fill;
        let row = u16::from(fader_cap_row(fill, self.view.meter.rows));
        let first = self.layout.rows.meter_top + 1;
        let cell = self.at(u16::from(self.layout.fader_col), first + row, 1);
        let cap = Rangef::point(y(fill)).expand(CAP / 2.0);
        let middle = within(cap, self.pen.grid().rect(cell).y_range());
        let cap = Rect::from_center_size(pos2(x, middle), vec2(column.width(), CAP));
        self.pen.round_block(cap, colour);
        painter.hline(
            cap.x_range(),
            cap.center().y,
            Stroke::new(1.0, theme::LABEL),
        );
    }
}

/// The middle of `mark` once it is moved into `cell`, by which the mouse takes
/// it.
fn within(mark: Rangef, cell: Rangef) -> f32 {
    let room = ((cell.span() - mark.span()) / 2.0).max(0.0);
    mark.center()
        .clamp(cell.center() - room, cell.center() + room)
}

/// `[CP]<Kick`: the kind and the key, `>` while the key is listened to.
fn insert_text(slot: &InsertSlotView) -> String {
    let arrow = if slot.listen { '>' } else { '<' };
    let key = slot.key.as_ref();
    let key = key.map_or_else(String::new, |key| format!("{arrow}{key}"));
    format!("[{}]{key}", slot.kind_label)
}

/// The colour of a meter at eighth `at` from the bottom.
fn band_colour(meter: &MeterView, at: u16) -> Color32 {
    if at < meter.yellow_from {
        theme::GREEN
    } else if at < meter.red_from {
        theme::YELLOW
    } else {
        theme::RED
    }
}
