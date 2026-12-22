//! The Mixer screen: strips side by side with the returns and the master
//! pinned at the right. Drawn from `MixerView` and its `MixerLayout`; the
//! frontend does no dB math.

use app_core::{MixerLayout, MixerView, MixerViewport, STRIP_PITCH, ViewSnapshot};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::Block;

use super::mixer_editor;
use super::mixer_strip::{Canvas, draw_strip};

/// Border rows and columns of the screen's block.
const BORDER: u16 = 2;
/// Name, flags, pan and dB rows of a strip.
const FIXED_STRIP_ROWS: u16 = 4;
/// The detail line under the strips.
const DETAIL_ROWS: u16 = 1;
const INSERT_ROWS: u8 = 4;
/// From this body height the strips have two send rows, else one.
const TALL_BODY: u16 = 25;
/// Columns kept for the pinned master.
const MASTER_COLS: u16 = STRIP_PITCH;

/// What fits in a body area of this size, for `App::set_viewport`.
pub fn viewport(body: Rect) -> MixerViewport {
    let inner_w = body.width.saturating_sub(BORDER);
    let send_rows = if body.height >= TALL_BODY { 2 } else { 1 };
    let used = BORDER + DETAIL_ROWS + FIXED_STRIP_ROWS + u16::from(INSERT_ROWS) + send_rows;
    let meter_rows = body
        .height
        .saturating_sub(used)
        .clamp(2, u16::from(u8::MAX));
    let strips =
        |reserved: u16| (inner_w.saturating_sub(reserved + MASTER_COLS) / STRIP_PITCH).max(1);
    MixerViewport {
        strips: strips(0),
        strips_with_editor: strips(mixer_editor::PANEL_WIDTH),
        meter_rows: u8::try_from(meter_rows).unwrap_or(u8::MAX),
        insert_rows: INSERT_ROWS,
        send_rows: u8::try_from(send_rows).unwrap_or(1),
    }
}

/// ` Mixer  3-9 of 14 `, with `\u{2039}` and `\u{203a}` when strips are
/// scrolled out on a side.
fn title(mixer: &MixerView) -> String {
    let shown = mixer.strips.len();
    if shown == 0 {
        return " Mixer ".to_owned();
    }
    let before = if mixer.first > 0 { "\u{2039}" } else { "" };
    let after = if mixer.first + shown < mixer.total {
        "\u{203a}"
    } else {
        ""
    };
    format!(
        " Mixer  {before}{}-{} of {}{after} ",
        mixer.first + 1,
        mixer.first + shown,
        mixer.total
    )
}

pub fn draw(frame: &mut Frame, area: Rect, view: &ViewSnapshot) {
    let Some(mixer) = &view.mixer else {
        return;
    };
    let block = Block::bordered().title(title(mixer));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let layout = &mixer.layout;
    let (x0, y0) = (area.x + layout.origin.0, area.y + layout.origin.1);
    let buf = frame.buffer_mut();
    for (i, strip) in mixer.strips.iter().enumerate() {
        let x = x0 + layout.first_strip_x + u16::try_from(i).unwrap_or(0) * layout.strip_pitch;
        let mut canvas = Canvas::new(buf, inner, (x, y0), layout.strip_width);
        draw_strip(&mut canvas, strip, layout);
    }
    let mut canvas = Canvas::new(buf, inner, (x0 + layout.master_x, y0), layout.strip_width);
    draw_strip(&mut canvas, &mixer.master, layout);
    draw_dividers(&mut Canvas::new(buf, inner, (x0, y0), u16::MAX), layout);
    let detail_row = layout.rows.meter_top + layout.rows.meter_rows;
    let mut line = Canvas::new(buf, inner, (x0, y0), u16::MAX);
    line.text((0, detail_row), &mixer.detail, Style::new().fg(Color::Gray));
    mixer_editor::draw(frame, area, mixer);
}

/// `\u{2502}` in the gap before the first return and before the master.
fn draw_dividers(canvas: &mut Canvas, layout: &MixerLayout) {
    let dim = Style::new().fg(Color::DarkGray);
    for x in &layout.divider_x {
        for row in 0..layout.rows.meter_top + layout.rows.meter_rows {
            canvas.put((*x, row), "\u{2502}", dim);
        }
    }
}
