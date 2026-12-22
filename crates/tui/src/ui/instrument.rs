//! The Instrument screen: the parameter list on the left, three braille
//! plots (envelopes, filter response, waveform) on the right.

use app_core::{Curve, InstrumentView, ParamRowView, ViewSnapshot, note_name};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use super::braille::Plot;

/// Width of the list column, borders included.
pub(super) const LIST_WIDTH: u16 = 46;
/// Cells of a value bar.
const BAR_CELLS: usize = 8;
/// Characters of the parameter name column.
const LABEL_CHARS: usize = 20;
/// Characters of the value column.
const VALUE_CHARS: usize = 10;

pub fn draw(frame: &mut Frame, area: Rect, view: &ViewSnapshot) {
    let Some(inst) = &view.instrument else {
        return;
    };
    let [header, body] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    frame.render_widget(header_line(inst, view.roll.cursor.pitch), header);
    let [list, plots] =
        Layout::horizontal([Constraint::Length(LIST_WIDTH), Constraint::Fill(1)]).areas(body);
    draw_list(frame, list, inst);
    draw_plots(frame, plots, inst);
}

/// Patch, the track it belongs to, the audition pitch and the shared note.
fn header_line(inst: &InstrumentView, cursor_pitch: u8) -> Line<'static> {
    let mut text = format!(
        " {}  track {} (from Pattern)  ",
        inst.patch_name, inst.track_name
    );
    match inst.audition {
        Some(pitch) => text.push_str(&format!(
            "AUD {} (gate {} ms, no key release)",
            note_name(pitch),
            inst.gate_ms
        )),
        None => text.push_str(&format!("AUD pitch {}", note_name(cursor_pitch))),
    }
    if inst.shared_by_tracks > 1 {
        text.push_str(&format!("  shared by {} tracks", inst.shared_by_tracks));
    }
    Line::styled(text, Style::new().add_modifier(Modifier::BOLD))
}

/// The first visible row so that `selected` is in view, centred when it can be.
pub(super) fn scroll_offset(total: usize, selected: usize, height: usize) -> usize {
    let max = total.saturating_sub(height);
    selected.saturating_sub(height / 2).min(max)
}

fn draw_list(frame: &mut Frame, area: Rect, inst: &InstrumentView) {
    let block = Block::bordered().title(" Parameters ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let height = usize::from(inner.height);
    let first = scroll_offset(inst.rows.len(), inst.selected, height);
    let lines: Vec<Line> = inst
        .rows
        .iter()
        .enumerate()
        .skip(first)
        .take(height)
        .map(|(i, row)| row_line(row, i == inst.selected))
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

/// `████░░░░` for a value at `fill` (0..=1) of its range.
pub(super) fn bar(fill: f32) -> String {
    let lit = ((fill.clamp(0.0, 1.0) * BAR_CELLS as f32).round() as usize).min(BAR_CELLS);
    format!(
        "{}{}",
        "\u{2588}".repeat(lit),
        "\u{2591}".repeat(BAR_CELLS - lit)
    )
}

pub(super) fn row_line(row: &ParamRowView, selected: bool) -> Line<'static> {
    if row.header {
        return Line::styled(
            format!("\u{2500}\u{2500} {} ", row.label),
            Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        );
    }
    let text = format!(
        "{:<LABEL_CHARS$.LABEL_CHARS$} {:>VALUE_CHARS$.VALUE_CHARS$} {}",
        row.label,
        row.value_text,
        bar(row.fill)
    );
    let style = match (selected, row.is_default) {
        (true, _) => Style::new().add_modifier(Modifier::REVERSED),
        (false, true) => Style::new(),
        (false, false) => Style::new().add_modifier(Modifier::BOLD),
    };
    Line::from(Span::styled(text, style))
}

fn draw_plots(frame: &mut Frame, area: Rect, inst: &InstrumentView) {
    let [env, filter, wave] = Layout::vertical([Constraint::Fill(1); 3]).areas(area);
    plot_panel(
        frame,
        env,
        "ENV  amp (green), filter (yellow), log time",
        &[
            (&inst.env_amp, Color::Green),
            (&inst.env_filter, Color::Yellow),
        ],
    );
    plot_panel(
        frame,
        filter,
        "FILTER  20 Hz..20 kHz, cutoff marked",
        &[(&inst.filter, Color::Cyan)],
    );
    plot_panel(
        frame,
        wave,
        "WAVE  one cycle, selected oscillator",
        &[(&inst.wave, Color::Magenta)],
    );
}

/// A caption line over a plot of `curves` (the first curve's marks are drawn).
fn plot_panel(frame: &mut Frame, area: Rect, caption: &str, curves: &[(&Curve, Color)]) {
    let [cap, plot_area] =
        Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    frame.render_widget(
        Line::styled(format!(" {caption}"), Style::new().fg(Color::Gray)),
        cap,
    );
    let buf = frame.buffer_mut();
    let mut marks = Plot::new(plot_area.width, plot_area.height);
    if let Some((first, _)) = curves.first() {
        draw_marks(&mut marks, first);
    }
    marks.render(buf, plot_area, Style::new().fg(Color::DarkGray));
    for (curve, color) in curves {
        let mut plot = Plot::new(plot_area.width, plot_area.height);
        draw_curve(&mut plot, curve);
        plot.render(buf, plot_area, Style::new().fg(*color));
    }
}

/// Dot column of `x` (0..=1) on a canvas `dots` wide.
fn dot_x(x: f32, dots: i32) -> i32 {
    (x.clamp(0.0, 1.0) * (dots - 1).max(0) as f32).round() as i32
}

/// Dot row of `y` (0..=1, up) on a canvas `dots` high.
fn dot_y(y: f32, dots: i32) -> i32 {
    ((1.0 - y.clamp(0.0, 1.0)) * (dots - 1).max(0) as f32).round() as i32
}

fn draw_curve(plot: &mut Plot, curve: &Curve) {
    let (w, h) = (plot.dots_wide(), plot.dots_high());
    let last = curve.points.len().saturating_sub(1).max(1) as f32;
    let mut prev: Option<(i32, i32)> = None;
    for (i, y) in curve.points.iter().enumerate() {
        if !y.is_finite() {
            prev = None;
            continue;
        }
        let at = (dot_x(i as f32 / last, w), dot_y(*y, h));
        plot.line(prev.unwrap_or(at), at);
        prev = Some(at);
    }
}

/// Vertical dotted lines at the marks.
fn draw_marks(plot: &mut Plot, curve: &Curve) {
    let (w, h) = (plot.dots_wide(), plot.dots_high());
    for mark in curve.marks.iter().filter(|m| m.is_finite()) {
        let x = dot_x(*mark, w);
        for y in (0..h).step_by(2) {
            plot.set(x, y);
        }
    }
}
