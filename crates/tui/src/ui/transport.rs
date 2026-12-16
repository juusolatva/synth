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
    frame.render_widget(transport_line(&view.transport, &view.patch_name), transport);
    frame.render_widget(audio_line(view, usize::from(area.width)), audio);
}

fn transport_line(t: &TransportView, patch: &str) -> Line<'static> {
    let (glyph, color) = if t.playing {
        ("\u{25b6}", Color::Green)
    } else {
        ("\u{25a0}", Color::Gray)
    };
    let (num, den) = t.time_signature;
    Line::from(vec![
        Span::styled(format!(" {glyph} "), Style::new().fg(color)),
        Span::raw(format!(
            "{}  {}  {:.1} BPM {num}/{den}  {}  patch: {patch}",
            t.position_bbt(),
            t.position_time(),
            t.bpm,
            t.loop_label(),
        )),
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
            cpu,
            xruns,
            stream_error,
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
            spans.extend(meter(*peak_db));
            let fader = if *fader_db <= app_core::FADER_MIN_DB {
                "  -inf".to_owned()
            } else {
                format!("{fader_db:+6.1}")
            };
            spans.push(Span::raw(format!("  fader {fader} dB")));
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

/// Peak meter: green below -12 dBFS, yellow up to -3, red above (PLAN.md 6.4).
fn meter(peak_db: f32) -> Vec<Span<'static>> {
    let fill = ((peak_db - METER_FLOOR_DB) / -METER_FLOOR_DB * METER_CELLS as f32)
        .round()
        .clamp(0.0, METER_CELLS as f32) as usize;
    let color = if peak_db > -3.0 {
        Color::Red
    } else if peak_db > -12.0 {
        Color::Yellow
    } else {
        Color::Green
    };
    let label = if peak_db <= METER_FLOOR_DB {
        "  -inf".to_owned()
    } else {
        format!("{peak_db:6.1}")
    };
    vec![
        Span::styled("\u{2588}".repeat(fill), Style::new().fg(color)),
        Span::styled(
            "\u{b7}".repeat(METER_CELLS - fill),
            Style::new().fg(Color::DarkGray),
        ),
        Span::raw(format!(" {label} dBFS")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_fill_and_color() {
        let spans = meter(-30.0);
        assert_eq!(
            spans[0].content.chars().count(),
            10,
            "half of a 60 dB scale"
        );
        assert_eq!(spans[0].style.fg, Some(Color::Green));
        assert_eq!(meter(-6.0)[0].style.fg, Some(Color::Yellow));
        assert_eq!(meter(0.0)[0].style.fg, Some(Color::Red));
        assert_eq!(meter(10.0)[0].content.chars().count(), METER_CELLS);
        assert_eq!(meter(-200.0)[0].content.chars().count(), 0);
    }

    #[test]
    fn truncate_marks_the_cut() {
        assert_eq!(truncate("abcdef", 4), "abc~");
        assert_eq!(truncate("abcd", 4), "abcd");
        assert_eq!(truncate("abc", 0), "~");
    }
}
