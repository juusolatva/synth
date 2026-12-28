//! Rendering. Draws only from a [`ViewSnapshot`]; never touches app state.

mod arrangement;
mod automation;
mod braille;
mod glyphs;
mod instrument;
mod matrix;
mod mixer;
mod mixer_editor;
mod mixer_strip;
mod overlay;
mod palette;
mod piano_roll;
mod ruler;
mod transport;
mod velocity_lane;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_arrangement;
#[cfg(test)]
mod tests_automation;
#[cfg(test)]
mod tests_channel;
#[cfg(test)]
mod tests_drums;
#[cfg(test)]
mod tests_help;
#[cfg(test)]
mod tests_instrument;
#[cfg(test)]
mod tests_matrix;
#[cfg(test)]
mod tests_mixer;
#[cfg(test)]
mod tests_pattern;
#[cfg(test)]
mod tests_pointer_arr;
#[cfg(test)]
mod tests_pointer_channel;
#[cfg(test)]
mod tests_pointer_common;
#[cfg(test)]
mod tests_pointer_inst;
#[cfg(test)]
mod tests_pointer_mixer;
#[cfg(test)]
mod tests_pointer_roll;
#[cfg(test)]
mod tests_presets;
#[cfg(test)]
mod tests_recover;

use app_core::{ArrGeom, CellRect, InstGeom, MixerViewport, Mode, Screen, ViewSnapshot, Viewport};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Tabs, Wrap};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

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

/// `rect` in app-core's cell geometry.
fn cell_rect(rect: Rect) -> CellRect {
    CellRect::new(rect.x, rect.y, rect.width, rect.height)
}

/// `rect` back as a ratatui rectangle.
fn rect_of(cells: CellRect) -> Rect {
    Rect::new(cells.x, cells.y, cells.w, cells.h)
}

/// What the screens can show in a terminal of this size, and where their
/// body is, for `App::set_viewport`.
#[must_use]
pub fn viewport(area: Rect) -> Viewport {
    let body = cell_rect(areas(area).body);
    let (arr_cols, arr_tracks) = ArrGeom::new(body).viewport_counts();
    let help = overlay::help_page(area);
    Viewport {
        arr_cols,
        arr_tracks,
        mixer: MixerViewport::fit(body),
        inst_rows: InstGeom::new(body).rows(),
        area: cell_rect(area),
        body,
        too_small: too_small(area),
        help_rows: help.height,
        help_cols: help.width,
        ..piano_roll::viewport(rect_of(body))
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
        Screen::Mixer => mixer::draw(frame, a.body, view),
    }

    draw_status(frame, a.status, view);

    if let Some(picker) = &view.picker {
        overlay::picker(frame, area, picker);
    }
    if let Some(help) = &view.help {
        overlay::help(frame, area, help);
    }
    if let Some(question) = &view.question {
        overlay::question(frame, area, question);
    }
}

fn draw_status(frame: &mut Frame, area: Rect, view: &ViewSnapshot) {
    let entry = view
        .instrument
        .as_ref()
        .and_then(|i| i.entry.as_ref())
        .filter(|_| view.mode == Mode::Text);
    let width = usize::from(area.width);
    if let Some(text) = &view.command_line {
        let (label, hint) = view
            .prompt
            .as_ref()
            .map_or((":", String::new()), |p| (p.label, format!("  {}", p.hint)));
        // The prompt and the cursor stay; the tail of the text is what shows.
        let room = width.saturating_sub(label.width() + 1 + hint.width());
        let text = tail_columns(text, room);
        frame.render_widget(Line::from(format!("{label}{text}\u{2588}{hint}")), area);
    } else if let Some(text) = entry {
        let text = tail_columns(text, width.saturating_sub(ENTRY_HINT.width() + 1));
        frame.render_widget(Line::from(format!("{text}_{ENTRY_HINT}")), area);
    } else {
        frame.render_widget(
            Line::from(view.status.as_str()).style(Style::new().add_modifier(Modifier::REVERSED)),
            area,
        );
    }
}

/// What follows the cursor of a typed entry.
const ENTRY_HINT: &str = "  enter:set esc:cancel";

/// The end of `text` that fits in `width` display columns, so a long line
/// still shows what was typed last. A wide char that would straddle the cut is dropped.
fn tail_columns(text: &str, width: usize) -> String {
    let mut used = 0;
    let mut kept: Vec<char> = text
        .chars()
        .rev()
        .take_while(|c| {
            used += c.width().unwrap_or(0);
            used <= width
        })
        .collect();
    kept.reverse();
    kept.into_iter().collect()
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
