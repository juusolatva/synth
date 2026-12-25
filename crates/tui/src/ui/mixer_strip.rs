//! One Mixer strip, drawn from a `StripView` at the cells `MixerLayout`
//! gives. Nothing is ever written outside the strip's own columns.

use app_core::{
    Area, InsertSlotView, MeterView, MixerLayout, PanThumb, SendView, StripKind, StripView,
    fader_cap_row,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

use super::glyphs::{hbar_cell, vbar_cell};
use super::instrument::{AUTO_MARK, mark_style};
use super::palette::{LABEL_FG, track_colour};

/// Fader over 0 dB: an own colour, not in the track palette.
pub(super) const OVER: Style = Style::new()
    .fg(Color::LightRed)
    .add_modifier(Modifier::BOLD);
const DIM: Style = Style::new().fg(Color::DarkGray);
const PLAIN: Style = Style::new().fg(Color::Gray);
/// Where the keys are, on the cursor strip.
const FOCUS: Style = Style::new()
    .fg(Color::Gray)
    .add_modifier(Modifier::REVERSED);
/// The focused first row of an area that has nothing in it yet.
const ADD_INSERT: &str = "+ insert";
const ADD_SEND: &str = "+ send";
/// The first column of a send's level bar.
const SEND_BAR: u16 = 7;
/// The column of an automated fader's mark, after its value.
const FADER_MARK: u16 = 5;
const FADER_TRACK: &str = "\u{2502}";
const FADER_CAP: &str = "\u{25c6}";
const ZERO_TICK: &str = "\u{2508}";
const HOLD: &str = "\u{2594}";
const EMPTY_SLOT: &str = "\u{b7}";

/// A strip's cells: `(col, row)` are offsets from its top-left corner, and a
/// write outside `width` or the clip rectangle is dropped.
pub(super) struct Canvas<'a> {
    buf: &'a mut Buffer,
    clip: Rect,
    x: u16,
    y: u16,
    width: u16,
}

impl<'a> Canvas<'a> {
    pub(super) fn new(buf: &'a mut Buffer, clip: Rect, at: (u16, u16), width: u16) -> Self {
        Self {
            buf,
            clip,
            x: at.0,
            y: at.1,
            width,
        }
    }

    pub(super) fn put(&mut self, at: (u16, u16), symbol: &str, style: Style) {
        let (col, row) = at;
        let (x, y) = (self.x.saturating_add(col), self.y.saturating_add(row));
        if col < self.width && self.clip.contains((x, y).into()) {
            self.buf[(x, y)].set_symbol(symbol).set_style(style);
        }
    }

    /// `text` from `col`, clipped to the strip, one character per cell (a
    /// character that is not one cell wide is drawn as `?`).
    pub(super) fn text(&mut self, at: (u16, u16), text: &str, style: Style) {
        let (col, row) = at;
        for (i, c) in text.chars().enumerate() {
            let mut buf = [0; 4];
            let s: &str = c.encode_utf8(&mut buf);
            let s = if Span::raw(s).width() == 1 { s } else { "?" };
            let at = col.saturating_add(u16::try_from(i).unwrap_or(u16::MAX));
            self.put((at, row), s, style);
        }
    }
}

pub(super) fn draw_strip(canvas: &mut Canvas, strip: &StripView, layout: &MixerLayout) {
    draw_name(canvas, strip, layout);
    draw_flags(canvas, strip, layout);
    draw_pan(canvas, strip, layout);
    draw_db(canvas, strip, layout);
    draw_inserts(canvas, strip, layout);
    draw_sends(canvas, strip, layout);
    draw_empty_focus(canvas, strip, layout);
    draw_meter(canvas, strip, layout);
}

fn draw_name(canvas: &mut Canvas, strip: &StripView, layout: &MixerLayout) {
    let colour = track_colour(strip.colour);
    // Only the selected name is a filled block, so it stands out in the row.
    let style = if strip.selected {
        Style::new()
            .fg(LABEL_FG)
            .bg(colour)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(colour)
    };
    let width = usize::from(layout.strip_width);
    let label = format!("{:<width$}", format!("{} {}", strip.label, strip.name));
    canvas.text((0, layout.rows.name), &label, style);
}

fn draw_flags(canvas: &mut Canvas, strip: &StripView, layout: &MixerLayout) {
    let row = layout.rows.flags;
    let cells = layout.flag_cells;
    if strip.kind != StripKind::Master {
        let mute = if strip.muted {
            Style::new().fg(Color::Black).bg(Color::Red)
        } else {
            PLAIN
        };
        canvas.put((u16::from(cells.mute), row), "M", mute);
        let solo = match (strip.soloed, strip.solo_disabled) {
            (_, true) => DIM,
            (true, false) => Style::new().fg(Color::Black).bg(Color::Yellow),
            (false, false) => PLAIN,
        };
        canvas.put((u16::from(cells.solo), row), "S", solo);
    }
    if strip.key_only {
        let key = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);
        canvas.put((u16::from(cells.key_only), row), "K", key);
    }
}

fn draw_pan(canvas: &mut Canvas, strip: &StripView, layout: &MixerLayout) {
    if strip.kind == StripKind::Master {
        return;
    }
    let (first, last) = layout.pan_cols;
    let thumb = u16::from(PanThumb::of(strip.pan).0);
    for (i, col) in (u16::from(first)..=u16::from(last)).enumerate() {
        let i = u16::try_from(i).unwrap_or(0);
        let (symbol, style) = match i {
            _ if i == thumb => ("\u{25cf}", Style::new().add_modifier(Modifier::BOLD)),
            0 => ("\u{25c4}", DIM),
            _ if col == u16::from(last) => ("\u{25ba}", DIM),
            _ => ("\u{b7}", DIM),
        };
        canvas.put((col, layout.rows.pan), symbol, style);
    }
}

fn draw_db(canvas: &mut Canvas, strip: &StripView, layout: &MixerLayout) {
    let mut style = if strip.fader_over { OVER } else { PLAIN };
    if strip.focus == Some(Area::Level) {
        style = style.add_modifier(Modifier::REVERSED);
    }
    let row = layout.rows.db;
    let fader: String = strip.fader_text.chars().take(5).collect();
    canvas.text((0, row), &fader, style);
    let pan: String = strip.pan_text.chars().take(4).collect();
    let start = layout.strip_width - u16::try_from(pan.chars().count()).unwrap_or(0);
    canvas.text((start, row), &pan, PLAIN);
    // Each mark by its value, in the cells between the two; a blank before
    // the pan's value where there is room for one.
    let pan_col = start.saturating_sub(2).max(FADER_MARK + 1);
    let marks = [(strip.fader_mark, FADER_MARK), (strip.pan_mark, pan_col)];
    for (mark, col) in marks {
        if let Some(mark) = mark {
            canvas.put((col, row), AUTO_MARK, mark_style(mark));
        }
    }
}

/// The `+n` mark of hidden slots, at the end of the last row of a block.
fn draw_more(canvas: &mut Canvas, layout: &MixerLayout, row: u16, more: u8) {
    if more > 0 {
        let at = layout.strip_width - 2;
        canvas.text((at, row), &format!("+{}", more.min(9)), PLAIN);
    }
}

fn insert_text(slot: &InsertSlotView, room: usize) -> String {
    let mut text = format!("[{}]", slot.kind_label);
    if let Some(key) = &slot.key {
        text.push(if slot.listen { '>' } else { '<' });
        text.push_str(key);
    }
    text.chars().take(room).collect()
}

fn draw_inserts(canvas: &mut Canvas, strip: &StripView, layout: &MixerLayout) {
    let rows = layout.rows.send_first - layout.rows.insert_first;
    for i in 0..rows {
        let row = layout.rows.insert_first + i;
        let Some(slot) = strip.inserts.get(usize::from(i)) else {
            canvas.put((0, row), EMPTY_SLOT, DIM);
            continue;
        };
        let last_with_more = i + 1 == rows && strip.insert_more > 0;
        // The `+n` mark and a space before it.
        let room =
            usize::from(layout.strip_width).saturating_sub(if last_with_more { 3 } else { 0 });
        let mut style = if slot.bypassed { DIM } else { PLAIN };
        if slot.selected {
            style = style.add_modifier(Modifier::REVERSED);
        }
        canvas.text((0, row), &insert_text(slot, room), style);
    }
    draw_more(
        canvas,
        layout,
        layout.rows.send_first - 1,
        strip.insert_more,
    );
}

/// Marks the focused area when it has no slot to highlight.
fn draw_empty_focus(canvas: &mut Canvas, strip: &StripView, layout: &MixerLayout) {
    let (row, text) = match strip.focus {
        Some(Area::Inserts) if strip.inserts.is_empty() => (layout.rows.insert_first, ADD_INSERT),
        Some(Area::Sends) if strip.sends.is_empty() => (layout.rows.send_first, ADD_SEND),
        _ => return,
    };
    canvas.text((0, row), text, FOCUS);
}

fn draw_send(canvas: &mut Canvas, row: u16, send: &SendView) {
    let mut name = Style::new().fg(Color::Gray);
    if send.pre {
        name = name.add_modifier(Modifier::UNDERLINED);
    }
    let mut level = PLAIN;
    if send.selected {
        name = name.add_modifier(Modifier::REVERSED);
        level = level.add_modifier(Modifier::REVERSED);
    }
    canvas.text((0, row), &format!("{:<3}", send.name), name);
    canvas.text((3, row), &send.level_text, level);
    // The bar takes the columns after the name and the level, less one for
    // the mark of an automated send.
    let mut cells = canvas.width.saturating_sub(SEND_BAR);
    if let Some(mark) = send.mark {
        cells = cells.saturating_sub(1);
        canvas.put((SEND_BAR + cells, row), AUTO_MARK, mark_style(mark));
    }
    let eighths = (send.fill.clamp(0.0, 1.0) * f32::from(cells * 8)).round() as u16;
    for cell in 0..cells {
        let lit = eighths.saturating_sub(cell * 8).min(8);
        let at = (SEND_BAR + cell, row);
        canvas.put(at, hbar_cell(lit), Style::new().fg(Color::Cyan));
    }
}

fn draw_sends(canvas: &mut Canvas, strip: &StripView, layout: &MixerLayout) {
    for (i, send) in strip.sends.iter().enumerate() {
        let row = layout.rows.send_first + u16::try_from(i).unwrap_or(0);
        draw_send(canvas, row, send);
    }
    let last = layout.rows.meter_top - 1;
    draw_more(canvas, layout, last, strip.send_more);
}

/// The colour of the meter cell whose top eighth is `idx`.
pub(super) fn band(meter: &MeterView, idx: u16) -> Color {
    if idx < meter.yellow_from {
        Color::Green
    } else if idx < meter.red_from {
        Color::Yellow
    } else {
        Color::Red
    }
}

/// A meter column of `channel`: bars from the bottom, a hold mark where no
/// bar reaches.
fn draw_meter_column(canvas: &mut Canvas, meter: &MeterView, col: u16, top: (u16, usize)) {
    let rows = u16::from(meter.rows);
    let (fill, hold) = (meter.fill_eighths[top.1], meter.hold_eighth[top.1]);
    for r in 0..rows {
        let from_bottom = rows - 1 - r;
        let in_cell = fill.saturating_sub(from_bottom * 8).min(8);
        let at = top.0 + r;
        if in_cell > 0 {
            let style = Style::new().fg(band(meter, from_bottom * 8 + in_cell - 1));
            canvas.put((col, at), vbar_cell(in_cell), style);
        } else if hold > 0 && (hold - 1) / 8 == from_bottom {
            canvas.put((col, at), HOLD, Style::new().fg(band(meter, hold - 1)));
        }
    }
}

/// The gain-reduction column: filled from the top, the last cell by the
/// reversed lower-eighth trick (a lower block inverted leaves the top lit).
fn draw_gr(canvas: &mut Canvas, meter: &MeterView, col: u16, top: u16) {
    let red = Style::new().fg(Color::Red);
    for r in 0..u16::from(meter.rows) {
        let lit = meter.gr_eighths.saturating_sub(r * 8).min(8);
        match lit {
            0 => {}
            8 => canvas.put((col, top + r), vbar_cell(8), red),
            n => canvas.put(
                (col, top + r),
                vbar_cell(8 - n),
                red.add_modifier(Modifier::REVERSED),
            ),
        }
    }
}

fn draw_fader(canvas: &mut Canvas, strip: &StripView, col: u16, top: u16) {
    let rows = strip.meter.rows;
    for r in 0..u16::from(rows) {
        canvas.put((col, top + r), FADER_TRACK, DIM);
    }
    let zero = u16::from(fader_cap_row(strip.zero_db_fill, rows));
    canvas.put((col, top + zero), ZERO_TICK, PLAIN);
    let cap = u16::from(fader_cap_row(strip.fader_fill, rows));
    let style = if strip.fader_over {
        OVER
    } else {
        Style::new().add_modifier(Modifier::BOLD)
    };
    canvas.put((col, top + cap), FADER_CAP, style);
}

fn draw_meter(canvas: &mut Canvas, strip: &StripView, layout: &MixerLayout) {
    let meter = &strip.meter;
    let block = layout.rows.meter_top;
    let bars = block + 1;
    let (left, right) = layout.meter_cols;
    if meter.clipped {
        let clip = Style::new().fg(Color::Red).add_modifier(Modifier::BOLD);
        let row = block + u16::from(layout.clip_row);
        canvas.put((u16::from(left), row), "!", clip);
        canvas.put((u16::from(right), row), "!", clip);
    }
    draw_meter_column(canvas, meter, u16::from(left), (bars, 0));
    draw_meter_column(canvas, meter, u16::from(right), (bars, 1));
    draw_fader(canvas, strip, u16::from(layout.fader_col), bars);
    draw_gr(canvas, meter, u16::from(layout.gr_col), bars);
}
