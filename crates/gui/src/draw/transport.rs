//! The transport bar: title, position, tempo, loop and audio state.

use app_core::{AudioView, CellRect, FADER_MIN_DB, TransportView, ViewSnapshot};
use eframe::egui::{Color32, Rect, Stroke, pos2};

use super::{pen::Pen, theme};

const METER_FLOOR_DB: f32 = -60.0;
const METER_COLS: u16 = 20;

pub(super) fn draw(pen: &Pen, area: CellRect, view: &ViewSnapshot) {
    pen.fill(area, theme::PANEL);
    let row = |y: u16| CellRect::new(area.x + 1, area.y + y, area.w.saturating_sub(1), 1);
    pen.line(row(0), &view.title, theme::BRIGHT);
    draw_transport(pen, row(1), view);
    draw_audio(pen, row(2), view);
}

fn draw_transport(pen: &Pen, row: CellRect, view: &ViewSnapshot) {
    let t = &view.transport;
    draw_state(pen, row, t);
    let after = CellRect::new(row.x + 3, row.y, row.w.saturating_sub(3), 1);
    let count = t
        .count_in
        .map_or_else(String::new, |beats| format!("COUNT {beats}  "));
    let (num, den) = t.time_signature;
    let flag = |on: bool, name: &'static str| if on { name } else { "" };
    let sound = view.kit_name.as_ref().map_or_else(
        || format!("patch: {}", view.patch_name),
        |kit| format!("kit: {kit}"),
    );
    let position = format!("{}  {}", t.position_bbt(), t.position_time());
    let rest = format!(
        "  {:.1} BPM {num}/{den}  {}  SNAP {}{}{}  {sound}",
        t.bpm,
        t.loop_label(),
        t.snap_label,
        flag(t.click, "  CLICK"),
        flag(t.follow, "  FOLLOW"),
    );
    pen.spans(
        after,
        &[
            (&count, theme::YELLOW),
            (&position, theme::BRIGHT),
            (&rest, theme::TEXT),
        ],
    );
}

/// A dot while recording, a triangle while playing, else a square.
fn draw_state(pen: &Pen, row: CellRect, t: &TransportView) {
    let cells = pen.grid().rect(CellRect::new(row.x, row.y, 2, 1));
    let centre = cells.center();
    let r = cells.height() * 0.3;
    if t.recording {
        pen.painter().circle_filled(centre, r, theme::RED);
    } else if t.playing {
        let corners = [(-0.8, -1.0), (1.0, 0.0), (-0.8, 1.0)];
        let points = corners.map(|(x, y)| centre + eframe::egui::vec2(x, y) * r);
        let triangle =
            eframe::egui::Shape::convex_polygon(points.to_vec(), theme::GREEN, Stroke::NONE);
        pen.painter().add(triangle);
    } else {
        let square = Rect::from_center_size(centre, eframe::egui::Vec2::splat(r * 1.7));
        pen.block(square, theme::DIM);
    }
}

fn draw_audio(pen: &Pen, row: CellRect, view: &ViewSnapshot) {
    match &view.audio {
        AudioView::Disabled => pen.line(row, "audio off (--no-audio)", theme::DIM),
        AudioView::Failed(why) => pen.line(row, &format!("NO AUDIO: {why}"), theme::RED),
        AudioView::Recovering {
            reason,
            failures,
            retry_in_ms,
            last_error,
        } => {
            let banner = format!(
                "AUDIO LOST: {reason}, retry in {}s (attempt {})  ",
                retry_in_ms.div_ceil(1000),
                failures + 1
            );
            let error = last_error.as_deref().unwrap_or_default();
            pen.spans(row, &[(&banner, theme::RED), (error, theme::TEXT)]);
        }
        AudioView::Running {
            device,
            fader_db,
            peak_db,
            peak_hold_db,
            cpu,
            xruns,
            stream_error,
            ..
        } => {
            let peak = Peak {
                db: *peak_db,
                hold_db: *peak_hold_db,
            };
            draw_meter(pen, CellRect::new(row.x, row.y, METER_COLS, 1), &peak);
            // The error first and the device last: the line is cut at the
            // right.
            let error = stream_error.map_or_else(String::new, |e| format!("ERR {e:?}  "));
            let midi = if view.midi { "  MIDI" } else { "" };
            let text = format!(
                "{} dBFS  fader {} dB  CPU {:.0}%  xruns {xruns}  loops {}{midi}  Output: {device}",
                level(*peak_db, METER_FLOOR_DB),
                level(*fader_db, FADER_MIN_DB),
                cpu * 100.0,
                view.transport.loops_wrapped,
            );
            let at = METER_COLS + 1;
            let after = CellRect::new(row.x + at, row.y, row.w.saturating_sub(at), 1);
            pen.spans(after, &[(&error, theme::RED), (&text, theme::TEXT)]);
        }
    }
}

struct Peak {
    db: f32,
    hold_db: f32,
}

/// A level in 5 cells, `-inf` at or below `floor`.
fn level(db: f32, floor: f32) -> String {
    if db <= floor {
        " -inf".to_owned()
    } else {
        format!("{db:5.1}")
    }
}

/// Green below -12 dBFS, yellow up to -3, red above (PLAN.md 6.4).
fn level_colour(db: f32) -> Color32 {
    if db > -3.0 {
        theme::RED
    } else if db > -12.0 {
        theme::YELLOW
    } else {
        theme::GREEN
    }
}

/// The peak as a bar, with a tick where it was last held.
fn draw_meter(pen: &Pen, cells: CellRect, peak: &Peak) {
    let rect = pen.grid().rect(cells).shrink2(eframe::egui::vec2(0.0, 5.0));
    pen.block(rect, theme::GRID_LINE);
    let x = |db: f32| {
        let fill = ((db - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0);
        rect.left() + fill * rect.width()
    };
    let bar = Rect::from_min_max(rect.min, pos2(x(peak.db), rect.bottom()));
    pen.block(bar, level_colour(peak.db));
    if peak.hold_db > METER_FLOOR_DB {
        let stroke = Stroke::new(2.0, level_colour(peak.hold_db));
        pen.painter().vline(x(peak.hold_db), rect.y_range(), stroke);
    }
}
