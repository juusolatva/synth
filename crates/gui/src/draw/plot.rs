//! The plots of the Instrument screen: the envelopes, the filter's response
//! and one cycle of the wave, one below another.

use app_core::{CellRect, Curve, InstrumentView};
use eframe::egui::{Color32, Pos2, Rect, Shape, Stroke, pos2, vec2};

use super::{pen::Pen, theme};

/// Points between a plot's border and its curves.
const MARGIN: f32 = 4.0;
/// The width of a curve in points.
const WIDTH: f32 = 1.5;
/// How many plots there is room for.
const PLOTS: u16 = 3;

/// A curve, what it is called and its colour.
type Named<'a> = (&'a str, &'a Curve, Color32);

struct Plot<'a> {
    title: &'a str,
    curves: &'a [Named<'a>],
    /// What the axis is.
    axis: &'a str,
}

/// The part of `area` for the plot `index`.
fn place(area: CellRect, index: u16) -> CellRect {
    let top = |index: u16| area.h * index / PLOTS;
    let (from, to) = (top(index), top(index + 1));
    CellRect::new(area.x, area.y + from, area.w, to - from)
}

pub(super) fn draw(pen: &Pen, area: CellRect, inst: &InstrumentView) {
    let envelopes = [
        ("amp", &inst.env_amp, theme::GREEN),
        ("filter", &inst.env_filter, theme::YELLOW),
        ("mod", &inst.env_mod, theme::RED),
    ];
    let plots = [
        Plot {
            title: "ENV",
            curves: &envelopes,
            axis: "log time",
        },
        Plot {
            title: "FILTER",
            curves: &[("", &inst.filter, theme::CYAN)],
            axis: "20 Hz..20 kHz, cutoff marked",
        },
        Plot {
            title: "WAVE",
            curves: &[("", &inst.wave, theme::MAGENTA)],
            axis: "one cycle, selected oscillator",
        },
    ];
    for (index, plot) in (0..).zip(&plots) {
        draw_plot(pen, place(area, index), plot);
    }
}

/// A caption over the curves. A plot with no curve, such as the wave of a
/// string, is left out.
fn draw_plot(pen: &Pen, cells: CellRect, plot: &Plot) {
    let filled = || plot.curves.iter().filter(|(_, c, _)| !c.points.is_empty());
    if cells.h < 2 || filled().next().is_none() {
        return;
    }
    let caption = CellRect::new(cells.x + 1, cells.y, cells.w.saturating_sub(1), 1);
    let mut spans = vec![(plot.title, theme::BRIGHT), ("  ", theme::TEXT)];
    for (name, _, colour) in filled().filter(|(name, ..)| !name.is_empty()) {
        spans.extend([(*name, *colour), ("  ", theme::TEXT)]);
    }
    spans.push((plot.axis, theme::DIM));
    pen.spans(caption, &spans);

    let below = CellRect::new(cells.x, cells.y + 1, cells.w, cells.h - 1);
    let frame = pen.grid().rect(below).shrink2(vec2(MARGIN, 0.0));
    pen.round_block(frame, theme::PANEL);
    pen.outline(frame, 1.0, theme::BORDER);
    let inside = frame.shrink(MARGIN);
    if let Some((_, curve, _)) = plot.curves.first() {
        draw_marks(pen, inside, curve);
    }
    for (_, curve, colour) in filled() {
        draw_curve(pen, inside, curve, *colour);
    }
}

/// `x` and `y` (0..=1, up) in `rect`.
fn at(rect: Rect, x: f32, y: f32) -> Pos2 {
    pos2(
        rect.left() + x.clamp(0.0, 1.0) * rect.width(),
        rect.bottom() - y.clamp(0.0, 1.0) * rect.height(),
    )
}

/// The curve, broken where a value is not finite.
fn draw_curve(pen: &Pen, rect: Rect, curve: &Curve, colour: Color32) {
    let last = curve.points.len().saturating_sub(1).max(1) as f32;
    let points: Vec<(f32, f32)> = (0u16..)
        .zip(&curve.points)
        .map(|(i, y)| (f32::from(i) / last, *y))
        .collect();
    for run in points.split(|(_, y)| !y.is_finite()) {
        let run: Vec<Pos2> = run.iter().map(|&(x, y)| at(rect, x, y)).collect();
        match run[..] {
            [] => {}
            [alone] => {
                pen.painter().circle_filled(alone, WIDTH, colour);
            }
            _ => {
                pen.painter()
                    .add(Shape::line(run, Stroke::new(WIDTH, colour)));
            }
        }
    }
}

/// Upright lines at the marks.
fn draw_marks(pen: &Pen, rect: Rect, curve: &Curve) {
    for mark in curve.marks.iter().filter(|m| m.is_finite()) {
        let x = at(rect, *mark, 0.0).x;
        let line = Stroke::new(1.0, theme::MUTED);
        pen.painter().vline(x, rect.y_range(), line);
    }
}
