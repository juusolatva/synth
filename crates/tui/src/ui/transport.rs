//! The transport bar: title, position, tempo, loop and audio state.

use app_core::{AudioView, TransportView, ViewSnapshot};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

/// Rows: title, transport, audio.
pub const HEIGHT: u16 = 3;

const METER_FLOOR_DB: f32 = -60.0;
const METER_CELLS: usize = 20;

pub fn draw(frame: &mut Frame, area: Rect, view: &ViewSnapshot) {
    let [title, transport, audio] = [0, 1, 2].map(|i| Rect {
        y: area.y + i,
        height: 1,
        ..area
    });
    let bold = Style::new().add_modifier(Modifier::BOLD);
    frame.render_widget(
        Line::from(Span::styled(format!(" synth  {}", view.title), bold)),
        title,
    );
    let sound = view.kit_name.as_ref().map_or_else(
        || format!("patch: {}", view.patch_name),
        |kit| format!("kit: {kit}"),
    );
    frame.render_widget(
        transport_line(&view.transport, &sound, usize::from(area.width)),
        transport,
    );
    frame.render_widget(audio_line(view, usize::from(area.width)), audio);
}

/// The transport line; the FOLLOW flag is dropped first when it does not fit `width`.
fn transport_line(t: &TransportView, sound: &str, width: usize) -> Line<'static> {
    let (glyph, color) = if t.recording {
        ("\u{25cf}REC", Color::Red)
    } else if t.playing {
        ("\u{25b6}", Color::Green)
    } else {
        ("\u{25a0}", Color::Gray)
    };
    let (num, den) = t.time_signature;
    let text = |follow: &str| {
        let count = t
            .count_in
            .map_or_else(String::new, |beats| format!("COUNT {beats}  "));
        let click = if t.click { "  CLICK" } else { "" };
        format!(
            "{count}{}  {}  {:.1} BPM {num}/{den}  {}  SNAP {}{click}{follow}  {sound}",
            t.position_bbt(),
            t.position_time(),
            t.bpm,
            t.loop_label(),
            t.snap_label,
        )
    };
    let mut body = text(if t.follow { "  FOLLOW" } else { "" });
    let lead = glyph.chars().count() + 2;
    if body.chars().count() + lead > width {
        body = text("");
    }
    Line::from(vec![
        Span::styled(format!(" {glyph} "), Style::new().fg(color)),
        Span::raw(body),
    ])
}

fn audio_line(view: &ViewSnapshot, width: usize) -> Line<'static> {
    match &view.audio {
        AudioView::Disabled => {
            Line::styled(" audio off (--no-audio)", Style::new().fg(Color::DarkGray))
        }
        AudioView::Failed(msg) => {
            Line::styled(format!(" NO AUDIO: {msg}"), Style::new().fg(Color::Red))
        }
        AudioView::Recovering {
            reason,
            failures,
            retry_in_ms,
            last_error,
        } => recovery_line(
            &Recovery {
                reason,
                failures: *failures,
                retry_in_ms: *retry_in_ms,
            },
            last_error.as_deref(),
            width,
        ),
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
            // The error comes first, and the device name last: the line is
            // clipped at the right edge, and a long name or a 3-digit xrun
            // count must not hide the error.
            let mut spans = Vec::new();
            if let Some(err) = stream_error {
                spans.push(Span::styled(
                    format!(" ERR {err:?} "),
                    Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
                ));
            }
            spans.push(Span::raw(format!(
                " CPU {:3.0}%  xruns {xruns}  loops {}  ",
                cpu * 100.0,
                view.transport.loops_wrapped
            )));
            spans.extend(meter(*peak_db, *peak_hold_db));
            let fader = if *fader_db <= app_core::FADER_MIN_DB {
                "  -inf".to_owned()
            } else {
                format!("{fader_db:+6.1}")
            };
            spans.push(Span::raw(format!("  fader {fader} dB")));
            if view.midi {
                spans.push(Span::raw("  MIDI"));
            }
            spans.push(Span::raw(format!("  Output: {device}")));
            Line::from(spans)
        }
    }
}

/// The recovery banner's numbers.
struct Recovery<'a> {
    reason: &'a str,
    failures: u32,
    retry_in_ms: u64,
}

/// ` AUDIO LOST: <reason>, retry in 2s (attempt 3) ` first on the line, then
/// the last error cut to the width that is left.
fn recovery_line(r: &Recovery, last_error: Option<&str>, width: usize) -> Line<'static> {
    let banner = format!(
        " AUDIO LOST: {}, retry in {}s (attempt {}) ",
        r.reason,
        r.retry_in_ms.div_ceil(1000),
        r.failures + 1
    );
    let room = width.saturating_sub(banner.chars().count() + 1);
    let mut spans = vec![Span::styled(
        banner,
        Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
    )];
    if let Some(err) = last_error.filter(|_| room > 0) {
        spans.push(Span::raw(truncate(err, room)));
    }
    Line::from(spans)
}

/// At most `max` characters, ending in `~` when cut.
fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let kept: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{kept}~")
}

/// Cells of the meter bar filled at `db`.
fn meter_cells(db: f32) -> usize {
    ((db - METER_FLOOR_DB) / -METER_FLOOR_DB * METER_CELLS as f32)
        .round()
        .clamp(0.0, METER_CELLS as f32) as usize
}

/// Green below -12 dBFS, yellow up to -3, red above (PLAN.md 6.4).
fn level_color(db: f32) -> Color {
    if db > -3.0 {
        Color::Red
    } else if db > -12.0 {
        Color::Yellow
    } else {
        Color::Green
    }
}

/// Peak meter with a hold tick (`|`) drawn where the held peak is above the
/// bar; when the hold is at the bar's end the bar itself shows it.
fn meter(peak_db: f32, hold_db: f32) -> Vec<Span<'static>> {
    let fill = meter_cells(peak_db);
    let hold_cells = meter_cells(hold_db);
    let dark = Style::new().fg(Color::DarkGray);
    let label = if peak_db <= METER_FLOOR_DB {
        "  -inf".to_owned()
    } else {
        format!("{peak_db:6.1}")
    };
    let mut spans = vec![Span::styled(
        "\u{2588}".repeat(fill),
        Style::new().fg(level_color(peak_db)),
    )];
    if hold_cells > fill {
        spans.push(Span::styled("\u{b7}".repeat(hold_cells - fill - 1), dark));
        spans.push(Span::styled(
            "|",
            Style::new()
                .fg(level_color(hold_db))
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            "\u{b7}".repeat(METER_CELLS - hold_cells),
            dark,
        ));
    } else {
        spans.push(Span::styled("\u{b7}".repeat(METER_CELLS - fill), dark));
    }
    spans.push(Span::raw(format!(" {label} dBFS")));
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_fill_and_color() {
        let spans = meter(-30.0, -30.0);
        assert_eq!(
            spans[0].content.chars().count(),
            10,
            "half of a 60 dB scale"
        );
        assert_eq!(spans[0].style.fg, Some(Color::Green));
        assert_eq!(meter(-6.0, -6.0)[0].style.fg, Some(Color::Yellow));
        assert_eq!(meter(0.0, 0.0)[0].style.fg, Some(Color::Red));
        assert_eq!(meter(10.0, 10.0)[0].content.chars().count(), METER_CELLS);
        assert_eq!(meter(-200.0, -200.0)[0].content.chars().count(), 0);
    }

    #[test]
    fn truncate_marks_the_cut() {
        assert_eq!(truncate("abcdef", 4), "abc~");
        assert_eq!(truncate("abcd", 4), "abcd");
        assert_eq!(truncate("abc", 0), "~");
    }
}
