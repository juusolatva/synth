//! The Mixer: the strips side by side, with the returns and the master pinned
//! at the right. Drawn from `MixerView` and its `MixerLayout`; no dB math here.

use app_core::{CellRect, MixerView, StripView, ViewSnapshot};
use eframe::egui::Stroke;

use super::{editor, pen::Pen, strip, theme};

pub(super) fn draw(pen: &Pen, area: CellRect, view: &ViewSnapshot) {
    let Some(mixer) = &view.mixer else {
        return;
    };
    pen.panel(area, &title(mixer));
    let layout = &mixer.layout;
    let origin = layout.absolute_origin(area);
    let height = layout.rows.meter_top + layout.rows.meter_rows;
    let draw_at = |x: u16, view: &StripView| {
        let cells = CellRect::new(origin.0 + x, origin.1, layout.strip_width, height);
        strip::draw(pen, cells, view, layout);
    };
    let columns = (layout.first_strip_x..).step_by(usize::from(layout.strip_pitch));
    for (x, view) in columns.zip(&mixer.strips) {
        draw_at(x, view);
    }
    draw_at(layout.master_x, &mixer.master);
    let line = Stroke::new(1.0, theme::BORDER);
    for x in &layout.divider_x {
        let gap = pen
            .grid()
            .rect(CellRect::new(origin.0 + x, origin.1, 1, height));
        pen.painter().vline(gap.center().x, gap.y_range(), line);
    }
    let width = area.w.saturating_sub(2);
    let detail = CellRect::new(origin.0, origin.1 + height, width, 1);
    pen.line(detail, &mixer.detail, theme::TEXT);
    editor::draw(pen, area, mixer);
}

/// `Mixer  3-9 of 14`, with an angle quote where strips are out of view.
fn title(mixer: &MixerView) -> String {
    let shown = mixer.strips.len();
    if shown == 0 {
        return "Mixer".to_owned();
    }
    let last = mixer.first + shown;
    let before = if mixer.first > 0 { "\u{2039}" } else { "" };
    let after = if last < mixer.total { "\u{203a}" } else { "" };
    format!(
        "Mixer  {before}{}-{last} of {}{after}",
        mixer.first + 1,
        mixer.total
    )
}
