//! Rendering. Draws only from a [`ViewSnapshot`]; never touches app state.

use app_core::{AudioView, Screen, ViewSnapshot, note_name};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Tabs, Wrap};

const METER_FLOOR_DB: f32 = -60.0;
const METER_CELLS: usize = 20;

pub fn draw(frame: &mut Frame, view: &ViewSnapshot) {
    let [header, tabs, body, status] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    frame.render_widget(header_line(view), header);

    let titles = Screen::ALL
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{} {}", i + 1, s.label()));
    let selected = Screen::ALL.iter().position(|s| *s == view.screen);
    frame.render_widget(
        Tabs::new(titles)
            .select(selected)
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED)),
        tabs,
    );

    frame.render_widget(
        Paragraph::new(body_text(&view.audio))
            .wrap(Wrap { trim: true })
            .block(Block::bordered().title(view.screen.label())),
        body,
    );

    frame.render_widget(
        Line::from(view.status.as_str()).style(Style::new().add_modifier(Modifier::REVERSED)),
        status,
    );
}

fn header_line(view: &ViewSnapshot) -> Line<'static> {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let mut spans = vec![Span::styled(format!(" {} ", view.title), bold)];
    match &view.audio {
        AudioView::Disabled => spans.push(Span::raw(" audio off")),
        AudioView::Failed(_) => spans.push(Span::styled(" no audio", Style::new().fg(Color::Red))),
        AudioView::Running {
            tone_on,
            tone_pitch,
            fader_db,
            peak_db,
            cpu,
            xruns,
            stream_error,
            ..
        } => {
            let hz = dsp::pitch::midi_to_hz(f32::from(*tone_pitch));
            let state = if *tone_on {
                Span::styled("▶", Style::new().fg(Color::Green))
            } else {
                Span::raw("■")
            };
            spans.push(Span::raw(" "));
            spans.push(state);
            spans.push(Span::raw(format!(
                " tone {:<4}{hz:7.1} Hz  ",
                note_name(*tone_pitch)
            )));
            let fader = if *fader_db <= app_core::FADER_MIN_DB {
                "  -inf".to_owned()
            } else {
                format!("{fader_db:+6.1}")
            };
            spans.push(Span::raw(format!("fader {fader} dB  ")));
            spans.extend(meter(*peak_db));
            spans.push(Span::raw(format!(
                "  cpu {:3.0}%  xruns {xruns}",
                cpu * 100.0
            )));
            if let Some(err) = stream_error {
                spans.push(Span::styled(
                    format!("  stream error: {err:?}"),
                    Style::new().fg(Color::Red),
                ));
            }
        }
    }
    Line::from(spans)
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
        Span::styled("█".repeat(fill), Style::new().fg(color)),
        Span::styled(
            "·".repeat(METER_CELLS - fill),
            Style::new().fg(Color::DarkGray),
        ),
        Span::raw(format!(" {label} dBFS")),
    ]
}

fn body_text(audio: &AudioView) -> Vec<Line<'static>> {
    match audio {
        AudioView::Disabled => vec![Line::from("Audio is off (--no-audio).")],
        AudioView::Failed(msg) => vec![
            Line::styled(
                format!("Could not open audio: {msg}"),
                Style::new().fg(Color::Red),
            ),
            Line::from("Try --list-devices, then --host / --device."),
        ],
        AudioView::Running { device, .. } => vec![
            Line::from(format!("Output: {device}")),
            Line::from(""),
            Line::from(
                "M1 test tone. Space starts and stops it, [ ] move a semitone, { } an octave, - + move the master fader.",
            ),
            Line::from("The real synth arrives in M2."),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::{Action, App};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn render_view(view: &ViewSnapshot, w: u16, h: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal.draw(|f| draw(f, view)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn running_view(peak_db: f32, fader_db: f32) -> ViewSnapshot {
        let mut v = App::new().view();
        v.audio = AudioView::Running {
            device: "Test Device".into(),
            tone_on: true,
            tone_pitch: 69,
            fader_db,
            peak_db,
            cpu: 0.05,
            xruns: 2,
            stream_error: None,
        };
        v
    }

    #[test]
    fn renders_shell() {
        let out = render_view(&App::new().view(), 80, 8);
        assert!(out.contains("synth"), "{out}");
        assert!(out.contains("1 Arr"), "{out}");
        assert!(out.contains("4 Mix"), "{out}");
        assert!(out.contains("q:quit"), "{out}");
        assert!(out.contains("audio off"), "{out}");
    }

    #[test]
    fn renders_selected_screen() {
        let mut app = App::new();
        app.dispatch(Action::ShowScreen(Screen::Mixer));
        assert!(render_view(&app.view(), 80, 8).contains("NORMAL  Mix"));
    }

    #[test]
    fn renders_running_audio() {
        let out = render_view(&running_view(-12.0, -3.0), 120, 10);
        assert!(out.contains("tone A4"), "{out}");
        assert!(out.contains("440.0 Hz"), "{out}");
        assert!(out.contains("fader   -3.0 dB"), "{out}");
        assert!(out.contains("-12.0 dBFS"), "{out}");
        assert!(out.contains("xruns 2"), "{out}");
        assert!(out.contains("Output: Test Device"), "{out}");
    }

    #[test]
    fn silent_meter_and_bottom_fader_show_minus_inf() {
        let out = render_view(&running_view(-60.0, app_core::FADER_MIN_DB), 120, 6);
        assert!(out.contains("fader   -inf dB"), "{out}");
        assert!(out.contains("-inf dBFS"), "{out}");
    }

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
    fn audio_error_is_shown() {
        let app = App::with_audio_error("build stream: device busy".into());
        let out = render_view(&app.view(), 100, 8);
        assert!(out.contains("no audio"), "{out}");
        assert!(out.contains("device busy"), "{out}");
    }

    #[test]
    fn tiny_terminal_does_not_panic() {
        render_view(&running_view(-1.0, 6.0), 1, 1);
        render_view(&App::with_audio_error("x".repeat(500)).view(), 3, 2);
    }
}
