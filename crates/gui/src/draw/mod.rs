//! Drawing. Only from a [`ViewSnapshot`]; never touches app state. Where
//! things lie comes from app-core's geometry, the same that its hit-tests use.

mod arrangement;
mod automation;
mod editor;
mod mixer;
mod overlay;
mod pattern;
mod pen;
mod ruler;
mod strip;
mod theme;
mod transport;
mod velocity_lane;

use app_core::{CellPos, CellRect, Mode, Screen, ViewSnapshot};
use eframe::egui::{Context, FontId, Painter, Vec2, vec2};

use crate::grid::{Grid, MIN_COLS, MIN_ROWS};
use pen::Pen;

/// The text size in points.
const FONT_SIZE: f32 = 13.0;
/// Points between two lines of text.
const LEADING: f32 = 3.0;
/// Cells of one tab.
const TAB_COLS: u16 = 9;
/// What follows the cursor of a typed value.
const ENTRY_HINT: &str = "  enter:set esc:cancel";

/// Once, before the first frame.
pub fn set_up(ctx: &Context) {
    // Ctrl chords belong to the keymap, also Ctrl with `+`, `-` or `q`.
    ctx.options_mut(|o| {
        o.zoom_with_keyboard = false;
        o.quit_shortcuts.clear();
    });
}

fn font() -> FontId {
    FontId::monospace(FONT_SIZE)
}

/// The size of a cell: one character of the font, one line.
pub fn cell_size(ctx: &Context) -> Vec2 {
    ctx.fonts_mut(|f| {
        vec2(
            f.glyph_width(&font(), 'M'),
            (f.row_height(&font()) + LEADING).round(),
        )
    })
}

/// Whether the GUI draws `screen`; the others are the terminal's for now.
pub fn is_drawn(screen: Screen) -> bool {
    matches!(
        screen,
        Screen::Arrangement | Screen::Pattern | Screen::Mixer
    )
}

/// The screen of the tab at column `col` of the tab row.
pub fn tab_at(col: u16) -> Option<Screen> {
    Screen::ALL.get(usize::from(col / TAB_COLS)).copied()
}

pub fn draw(painter: &Painter, grid: &Grid, view: &ViewSnapshot) {
    let pen = Pen::new(painter, *grid);
    pen.background();
    if grid.too_small() {
        draw_too_small(&pen);
        return;
    }
    let areas = grid.areas();
    transport::draw(&pen, areas.transport, view);
    draw_tabs(&pen, areas.tabs, view.screen);
    match view.screen {
        Screen::Arrangement => arrangement::draw(&pen, areas.body, view),
        Screen::Pattern => pattern::draw(&pen, areas.body, view),
        Screen::Mixer => mixer::draw(&pen, areas.body, view),
        other => draw_missing(&pen, areas.body, other),
    }
    draw_status(&pen, areas.status, view);
    if let Some(picker) = &view.picker {
        overlay::picker(&pen, picker);
    }
    if let Some(help) = &view.help {
        overlay::help(&pen, help);
    }
    if let Some(question) = &view.question {
        overlay::question(&pen, question);
    }
}

fn draw_tabs(pen: &Pen, area: CellRect, shown: Screen) {
    for (screen, x) in Screen::ALL
        .into_iter()
        .zip((0..).step_by(usize::from(TAB_COLS)))
    {
        let number = x / TAB_COLS + 1;
        let tab = CellRect::new(area.x + x, area.y, TAB_COLS - 1, 1);
        let colour = if screen == shown {
            pen.fill(tab, theme::TAB);
            theme::BRIGHT
        } else {
            theme::DIM
        };
        pen.line(tab, &format!(" {number} {}", screen.label()), colour);
    }
}

/// The body of a screen the GUI does not have.
fn draw_missing(pen: &Pen, area: CellRect, screen: Screen) {
    pen.panel(area, screen.label());
    let lines = [
        "This screen is only in the terminal version so far.",
        "Save with :w and open the song with `synth` to see it.",
        "The keys work here as they do there; clicks do nothing.",
    ];
    for (y, line) in (area.y + 2..).zip(lines) {
        let row = CellRect::new(area.x + 2, y, area.w.saturating_sub(4), 1);
        pen.line(row, line, theme::TEXT);
    }
}

fn draw_status(pen: &Pen, area: CellRect, view: &ViewSnapshot) {
    let entry = view
        .instrument
        .as_ref()
        .and_then(|i| i.entry.as_ref())
        .filter(|_| view.mode == Mode::Text);
    pen.fill(area, theme::BAR);
    if let Some(text) = &view.command_line {
        let (label, hint) = view
            .prompt
            .as_ref()
            .map_or((":", String::new()), |p| (p.label, format!("  {}", p.hint)));
        pen.typed(area, &format!("{label}{text}"), &hint);
    } else if let Some(text) = entry {
        pen.typed(area, text, ENTRY_HINT);
    } else {
        pen.line(area, &view.status, theme::BRIGHT);
    }
}

fn draw_too_small(pen: &Pen) {
    let area = pen.grid().area();
    let text = format!(
        "Window too small: {}x{} cells, need {MIN_COLS}x{MIN_ROWS}. q quits, Ctrl-c quits at once.",
        area.w, area.h
    );
    pen.paragraph(CellPos::new(1, 1), area.w.saturating_sub(2), &text);
}

#[cfg(test)]
pub(crate) mod tests;
