//! Rendering. Draws only from a [`ViewSnapshot`]; never touches app state.

mod arrangement;
mod braille;
mod instrument;
mod overlay;
mod piano_roll;
mod ruler;
mod transport;
mod velocity_lane;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_arrangement;
#[cfg(test)]
mod tests_instrument;
#[cfg(test)]
mod tests_pattern;

use app_core::{Mode, Screen, ViewSnapshot, Viewport};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph, Tabs, Wrap};

/// The smallest terminal the layout is designed for (PLAN.md 6.4).
pub const MIN_WIDTH: u16 = 100;
pub const MIN_HEIGHT: u16 = 30;

/// The screen split into its horizontal bands.
struct Areas {
    /// Title, transport and audio lines.
    transport: Rect,
    tabs: Rect,
    body: Rect,
    /// The status line, or the command line while it is open.
    status: Rect,
}

fn areas(area: Rect) -> Areas {
    let [transport, tabs, body, status] = Layout::vertical([
        Constraint::Length(transport::HEIGHT),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(area);
    Areas {
        transport,
        tabs,
        body,
        status,
    }
}

/// What the Pattern and Arrangement screens can show in a terminal of this
/// size, for `App::set_viewport`.
#[must_use]
pub fn viewport(area: Rect) -> Viewport {
    let body = areas(area).body;
    let arr = arrangement::viewport(body);
    Viewport {
        arr_cols: arr.arr_cols,
        arr_tracks: arr.arr_tracks,
        ..piano_roll::viewport(body)
    }
}

/// Whether the terminal is too small for the layout.
fn too_small(area: Rect) -> bool {
    area.width < MIN_WIDTH || area.height < MIN_HEIGHT
}

pub fn draw(frame: &mut Frame, view: &ViewSnapshot) {
    let area = frame.area();
    if too_small(area) {
        draw_too_small(frame, area);
        return;
    }
    let a = areas(area);
    transport::draw(frame, a.transport, view);

    let titles = Screen::ALL
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{} {}", i + 1, s.label()));
    let selected = Screen::ALL.iter().position(|s| *s == view.screen);
    frame.render_widget(
        Tabs::new(titles)
            .select(selected)
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED)),
        a.tabs,
    );

    match view.screen {
        Screen::Pattern => piano_roll::draw(frame, a.body, view),
        Screen::Arrangement => arrangement::draw(frame, a.body, view),
        Screen::Instrument => instrument::draw(frame, a.body, view),
        Screen::Mixer => placeholder(frame, a.body, "Mixer", "M12"),
    }

    draw_status(frame, a.status, view);

    if let Some(picker) = &view.picker {
        overlay::picker(frame, area, picker);
    }
    if let Some(help) = &view.help {
        overlay::help(frame, area, help);
    }
}

fn draw_status(frame: &mut Frame, area: Rect, view: &ViewSnapshot) {
    let entry = view
        .instrument
        .as_ref()
        .and_then(|i| i.entry.as_ref())
        .filter(|_| view.mode == Mode::Text);
    if let Some(text) = &view.command_line {
        frame.render_widget(Line::from(format!(":{text}\u{2588}")), area);
    } else if let Some(text) = entry {
        frame.render_widget(Line::from(format!("{text}_  enter:set esc:cancel")), area);
    } else {
        frame.render_widget(
            Line::from(view.status.as_str()).style(Style::new().add_modifier(Modifier::REVERSED)),
            area,
        );
    }
}

fn placeholder(frame: &mut Frame, area: Rect, name: &str, milestone: &str) {
    frame.render_widget(
        Paragraph::new(format!("The {name} screen arrives in {milestone}."))
            .style(Style::new().fg(Color::DarkGray))
            .wrap(Wrap { trim: true })
            .block(Block::bordered().title(name)),
        area,
    );
}

fn draw_too_small(frame: &mut Frame, area: Rect) {
    let text = format!(
        "Terminal too small: {}x{}, need {MIN_WIDTH}x{MIN_HEIGHT}. q quits, Ctrl-c quits at once.",
        area.width, area.height
    );
    frame.render_widget(
        Paragraph::new(text)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        area,
    );
}
