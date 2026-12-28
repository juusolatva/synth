//! The Instrument screen: the parameter list on the left, three braille
//! plots (envelopes, filter response, waveform) on the right.

use app_core::{
    AutoMark, BAR_CELLS, ChannelRowView, ChannelView, Curve, InstGeom, InstrumentView, LABEL_CHARS,
    PAD_ARROWS, ParamRowView, VALUE_CHARS, ViewSnapshot, note_name, page_title,
};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use super::braille::Plot;
use super::{cell_rect, matrix, mixer_editor, rect_of};

#[cfg(test)]
pub(super) use app_core::LIST_WIDTH;

pub fn draw(frame: &mut Frame, area: Rect, view: &ViewSnapshot) {
    let Some(inst) = &view.instrument else {
        return;
    };
    let geom = InstGeom::new(cell_rect(area));
    frame.render_widget(
        header_line(inst, view.roll.cursor.pitch),
        rect_of(geom.header()),
    );
    if let Some(page) = &inst.matrix {
        return matrix::draw(frame, geom.matrix(), inst, page);
    }
    draw_list(frame, rect_of(geom.list()), inst);
    draw_plots(frame, rect_of(geom.plots()), inst);
    if let Some(editor) = &inst.editor {
        mixer_editor::panel(frame, rect_of(geom.plots()), editor);
    }
}

/// The sound (a patch and its track, or a drum pad and its kit) with its
/// channel's marks, the audition pitch and the shared note.
fn header_line(inst: &InstrumentView, cursor_pitch: u8) -> Line<'static> {
    let marks: String = inst.marks.iter().map(|m| format!("  {m}")).collect();
    let mut text = inst.pad.as_ref().map_or_else(
        || {
            format!(
                " {}{marks}  track {} (from Pattern)",
                inst.patch_name, inst.track_name
            )
        },
        |pad| {
            format!(
                "{PAD_ARROWS}pad {}{marks}  (note {}, {} of {})  kit {}",
                inst.patch_name, pad.note, pad.number, pad.pads, pad.kit_name
            )
        },
    );
    let audition = match inst.audition {
        Some(pitch) => Some(format!(
            "AUD {} (gate {} ms, no key release)",
            note_name(pitch),
            inst.gate_ms
        )),
        // A pad's note is already in the header.
        None if inst.pad.is_some() => None,
        None => Some(format!("AUD pitch {}", note_name(cursor_pitch))),
    };
    let shared =
        (inst.shared_by_tracks > 1).then(|| format!("shared by {} tracks", inst.shared_by_tracks));
    // The pad header is long: the shared note goes first so it is not cut off.
    let tail = if inst.pad.is_some() {
        [shared, audition]
    } else {
        [audition, shared]
    };
    for part in tail.into_iter().flatten() {
        text.push_str("  ");
        text.push_str(&part);
    }
    Line::styled(text, Style::new().add_modifier(Modifier::BOLD))
}

fn draw_list(frame: &mut Frame, area: Rect, inst: &InstrumentView) {
    let block = Block::bordered().title(page_title(inst));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let height = usize::from(inner.height);
    let lines: Vec<Line> = match &inst.channel {
        Some(channel) => channel_lines(channel, inst.editor.is_some(), height),
        None => inst
            .rows
            .iter()
            .enumerate()
            .skip(inst.first)
            .take(height)
            .map(|(i, row)| row_line(row, i == inst.selected))
            .collect(),
    };
    frame.render_widget(Paragraph::new(lines), inner);
}

/// The visible lines of the Channel page. While the editor has the keys the
/// selected effect is marked `>` instead of reversed.
fn channel_lines(channel: &ChannelView, editing: bool, height: usize) -> Vec<Line<'static>> {
    let rows = channel.rows.iter().enumerate();
    rows.skip(channel.first)
        .take(height)
        .map(|(i, row)| channel_line(row, (i == channel.selected).then_some(editing)))
        .collect()
}

/// One line of the Channel page; `selected` is `Some(editing)` on the
/// selected row.
fn channel_line(row: &ChannelRowView, selected: Option<bool>) -> Line<'static> {
    if row.header {
        return header(&row.label);
    }
    let marker = if selected == Some(true) { ">" } else { "" };
    let label = format!("{marker}{}", row.label);
    // A row with no value, such as a note, keeps its whole text.
    let text = if row.value_text.is_empty() {
        label
    } else {
        let bar = row.fill.map_or_else(String::new, bar);
        let remove = if row.removable { " x" } else { "" };
        format!(
            "{label:<LABEL_CHARS$.LABEL_CHARS$} {:>VALUE_CHARS$.VALUE_CHARS$} {bar:<BAR_CELLS$}{remove}",
            row.value_text
        )
    };
    let style = match selected {
        Some(false) => Style::new().add_modifier(Modifier::REVERSED),
        Some(true) => Style::new().add_modifier(Modifier::BOLD),
        None => Style::new(),
    };
    Line::from(Span::styled(text, style))
}

fn header(label: &str) -> Line<'static> {
    Line::styled(
        format!("\u{2500}\u{2500} {label} "),
        Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
    )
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
        return header(&row.label);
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
    let mut line = vec![Span::styled(text, style)];
    if let Some(mark) = row.mark {
        line.push(Span::raw(" "));
        line.push(Span::styled(AUTO_MARK, mark_style(mark)));
    }
    Line::from(line)
}

/// Beside a parameter that its track automates.
pub(super) const AUTO_MARK: &str = "A";

/// Yellow, or dim while the lane is off.
pub(super) fn mark_style(mark: AutoMark) -> Style {
    let colour = match mark {
        AutoMark::On => Color::Yellow,
        AutoMark::Off => Color::DarkGray,
    };
    Style::new().fg(colour)
}

fn draw_plots(frame: &mut Frame, area: Rect, inst: &InstrumentView) {
    let [env, filter, wave] = Layout::vertical([Constraint::Fill(1); 3]).areas(area);
    let env_caption = if inst.env_mod.points.is_empty() {
        "ENV  amp (green), filter (yellow), log time"
    } else {
        "ENV amp (green), filter (yellow), mod (red), log time"
    };
    plot_panel(
        frame,
        env,
        env_caption,
        &[
            (&inst.env_amp, Color::Green),
            (&inst.env_filter, Color::Yellow),
            (&inst.env_mod, Color::Red),
        ],
    );
    plot_panel(
        frame,
        filter,
        "FILTER  20 Hz..20 kHz, cutoff marked",
        &[(&inst.filter, Color::Cyan)],
    );
    // A sound without a wave to show, such as a string, gets no caption.
    if !inst.wave.points.is_empty() {
        plot_panel(
            frame,
            wave,
            "WAVE  one cycle, selected oscillator",
            &[(&inst.wave, Color::Magenta)],
        );
    }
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
