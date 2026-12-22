//! The Mixer screen: strips side by side with the returns and the master
//! pinned at the right. Drawn from `MixerView` and its `MixerLayout`; the
//! frontend does no dB math.

use app_core::{MixerLayout, MixerView, ViewSnapshot};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::Block;

use super::mixer_editor;
use super::mixer_strip::{Canvas, draw_strip};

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
    let (x0, y0) = layout.absolute_origin(super::cell_rect(area));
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
