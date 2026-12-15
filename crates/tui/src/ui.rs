//! Rendering. Draws only from a [`ViewSnapshot`]; never touches app state.

use app_core::{Screen, ViewSnapshot};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph, Tabs};

pub fn draw(frame: &mut Frame, view: &ViewSnapshot) {
    let [header, tabs, body, status] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    frame.render_widget(
        Line::from(format!(" {}  ■ stopped  --- BPM", view.title))
            .style(Style::new().add_modifier(Modifier::BOLD)),
        header,
    );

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
        Paragraph::new("Nothing here yet. The engine arrives in M1.")
            .block(Block::bordered().title(view.screen.label())),
        body,
    );

    frame.render_widget(
        Line::from(view.status.as_str()).style(Style::new().add_modifier(Modifier::REVERSED)),
        status,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::{Action, App};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn render(app: &App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(60, 8)).unwrap();
        terminal.draw(|f| draw(f, &app.view())).unwrap();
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

    #[test]
    fn renders_shell() {
        let out = render(&App::new());
        assert!(out.contains("synth"), "{out}");
        assert!(out.contains("1 Arr"), "{out}");
        assert!(out.contains("4 Mix"), "{out}");
        assert!(out.contains("q:quit"), "{out}");
    }

    #[test]
    fn renders_selected_screen() {
        let mut app = App::new();
        app.dispatch(Action::ShowScreen(Screen::Mixer));
        assert!(render(&app).contains("NORMAL  Mix"));
    }

    #[test]
    fn tiny_terminal_does_not_panic() {
        let mut terminal = Terminal::new(TestBackend::new(1, 1)).unwrap();
        terminal.draw(|f| draw(f, &App::new().view())).unwrap();
    }
}
