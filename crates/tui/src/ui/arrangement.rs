//! The Arrangement screen: a header column with the tracks, a bar ruler and
//! two rows per track: the clip blocks with their pattern names, and under
//! them a braille preview of the clips' notes. It draws the window the view
//! model describes (`ArrangementView`); scrolling and zoom belong to
//! app-core.

use app_core::{
    ArrGeom, ArrangementView, ClipView, RulerKind, TRACK_ROWS, TrackRowView, ViewSnapshot,
    loop_marker_cols,
};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Paragraph};
use unicode_width::UnicodeWidthChar;

use super::palette::{LABEL_FG, track_colour};
use super::ruler;
use super::{cell_rect, rect_of};

/// Background of a muted clip.
const MUTED_BG: Color = Color::DarkGray;
/// Dot masks of braille cells start here.
const BRAILLE_BASE: u32 = 0x2800;
/// A bar line in the empty part of a track.
const BAR_LINE: &str = "\u{2502}";
/// A clip's end inside a column: `i` eighths of the column filled from the left.
const LEFT_EIGHTHS: [&str; 7] = [
    "\u{258f}", "\u{258e}", "\u{258d}", "\u{258c}", "\u{258b}", "\u{258a}", "\u{2589}",
];
const RIGHT_HALF: &str = "\u{2590}";
const RIGHT_EIGHTH: &str = "\u{2595}";

pub fn draw(frame: &mut Frame, area: Rect, view: &ViewSnapshot) {
    let Some(arr) = &view.arrangement else {
        return;
    };
    let title = format!(
        " Arrangement  snap {}  zoom {}/col ",
        arr.snap_label, arr.ticks_per_col
    );
    let block = Block::bordered().title(title);
    frame.render_widget(block, area);
    let geom = ArrGeom::new(cell_rect(area));
    let inner = rect_of(geom.inner());
    if geom.lane_cols() == 0 || inner.height == 0 {
        return;
    }
    let cols = arr.cols.min(geom.lane_cols());
    let lanes = Lanes::new(&geom, cols);
    let line = ruler::line(&arr.ruler, cols, geom.lanes().x - inner.x);
    frame.render_widget(Paragraph::new(line), rect_of(geom.ruler_row()));
    let buf = frame.buffer_mut();
    mark_loop(buf, &lanes, arr);
    for (i, track) in arr.tracks.iter().take(usize::from(lanes.rows)).enumerate() {
        let i = u16::try_from(i).unwrap_or(0);
        draw_header(buf, rect_of(geom.header(i)), track);
        let top = geom.track_top(i);
        draw_track(buf, Row { lanes: &lanes, top }, track, arr);
    }
    mark_playhead_and_cursor(buf, &lanes, arr);
}

/// Where the clip area is: its top-left cell, columns and track rows.
struct Lanes {
    x: u16,
    y: u16,
    cols: u16,
    rows: u16,
}

/// A track's first screen row in the clip area.
#[derive(Clone, Copy)]
struct Row<'a> {
    lanes: &'a Lanes,
    top: u16,
}

impl Lanes {
    /// The clip area of `geom`, `cols` columns wide.
    fn new(geom: &ArrGeom, cols: u16) -> Self {
        let lanes = geom.lanes();
        Self {
            x: lanes.x,
            y: lanes.y,
            cols,
            rows: geom.lane_rows(),
        }
    }

    /// The cell of column `col` at `y`, if the column is on screen.
    fn at(&self, col: u16, y: u16) -> Option<(u16, u16)> {
        (col < self.cols).then_some((self.x + col, y))
    }
}

/// The loop as reverse video over the ruler.
fn mark_loop(buf: &mut Buffer, lanes: &Lanes, arr: &ArrangementView) {
    let Some((start, end)) = arr.loop_cols else {
        return;
    };
    let first = u16::try_from(start.max(0)).unwrap_or(0);
    let last = u16::try_from(end.clamp(0, i32::from(lanes.cols))).unwrap_or(0);
    for col in first..last {
        if let Some((x, y)) = lanes.at(col, lanes.y - 1) {
            buf[(x, y)].modifier.insert(Modifier::REVERSED);
        }
    }
    mark_loop_edges(buf, lanes, arr);
}

/// The two edges the pointer can grab are underlined and bold.
fn mark_loop_edges(buf: &mut Buffer, lanes: &Lanes, arr: &ArrangementView) {
    let markers = loop_marker_cols(arr);
    let cells = [markers.start, markers.end]
        .into_iter()
        .flatten()
        .filter_map(|col| lanes.at(col, lanes.y - 1));
    for (x, y) in cells {
        buf[(x, y)]
            .modifier
            .insert(Modifier::BOLD | Modifier::UNDERLINED);
    }
}

fn draw_header(buf: &mut Buffer, area: Rect, track: &TrackRowView) {
    let marker = if track.selected { '>' } else { ' ' };
    let name = format!("{marker}{} {}", track.index + 1, track.name);
    let mut style = Style::new().fg(track_colour(track.colour));
    if track.selected {
        style = style.add_modifier(Modifier::BOLD);
    }
    // Limited by display width: wide characters must not spill into the lanes.
    let width = usize::from(area.width.saturating_sub(1));
    buf.set_stringn(area.x, area.y, name, width, style);
    let flags = format!(
        "  {}{}",
        if track.muted { 'M' } else { ' ' },
        if track.soloed { 'S' } else { ' ' }
    );
    buf.set_string(area.x, area.y + 1, flags, Style::new().fg(Color::Gray));
}

/// The bar lines, then the track's clips on top.
fn draw_track(buf: &mut Buffer, row: Row, track: &TrackRowView, arr: &ArrangementView) {
    let (lanes, top) = (row.lanes, row.top);
    for mark in arr.ruler.iter().filter(|m| m.kind == RulerKind::Bar) {
        for y in [top, top + 1] {
            if let Some((x, y)) = lanes.at(mark.col, y) {
                buf.set_string(x, y, BAR_LINE, Style::new().fg(Color::DarkGray));
            }
        }
    }
    for clip in &track.clips {
        draw_clip(buf, row, clip, track_colour(track.colour));
    }
}

/// The partial glyph of a clip's first column when the clip starts `start`
/// eighths into the grid, or `None` for a full cell.
fn left_edge(start: i32) -> Option<&'static str> {
    match 8 - start.rem_euclid(8) {
        1..=2 => Some(RIGHT_EIGHTH),
        3..=5 => Some(RIGHT_HALF),
        _ => None,
    }
}

/// The label as one char per terminal cell. `set_symbol` skips ratatui's
/// control-character filtering and the buffer diff assumes a one-cell glyph, so
/// control chars become spaces and chars that are not exactly one cell wide
/// (wide, zero-width, combining) become `?`.
fn clean_label(label: &str) -> Vec<char> {
    label
        .chars()
        .map(|c| {
            if c.is_control() {
                ' '
            } else if c.width() == Some(1) {
                c
            } else {
                '?'
            }
        })
        .collect()
}

/// How the cells of one clip look: its block style, edge style and label.
struct ClipCells<'a> {
    clip: &'a ClipView,
    body: Style,
    edge: Style,
    label: Vec<char>,
}

impl<'a> ClipCells<'a> {
    fn new(clip: &'a ClipView, colour: Color) -> Self {
        let bg = if clip.muted { MUTED_BG } else { colour };
        let mut body = Style::new().fg(LABEL_FG).bg(bg);
        if clip.selected {
            body = body.add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
        }
        Self {
            clip,
            body,
            edge: Style::new().fg(bg),
            label: clean_label(&clip.label),
        }
    }

    /// The glyph and style of column `col` of the clip (`first..last`).
    fn cell(&self, col: i32) -> (String, Style) {
        let clip = self.clip;
        let first = clip.start_eighths / 8;
        let last = (clip.end_eighths + 7) / 8;
        let (start_part, end_part) = (clip.start_eighths % 8, clip.end_eighths % 8);
        if last - first == 1 && clip.end_eighths - clip.start_eighths < 8 {
            let width = usize::try_from(clip.end_eighths - clip.start_eighths).unwrap_or(1);
            return (LEFT_EIGHTHS[width.clamp(1, 7) - 1].to_owned(), self.edge);
        }
        let lead = col == first && left_edge(clip.start_eighths).is_some();
        if lead {
            let glyph = left_edge(clip.start_eighths).unwrap_or(" ");
            return (glyph.to_owned(), self.edge);
        }
        if col == last - 1 && end_part != 0 {
            return (
                LEFT_EIGHTHS[usize::try_from(end_part - 1).unwrap_or(0)].to_owned(),
                self.edge,
            );
        }
        let skip = i32::from(start_part != 0 && left_edge(clip.start_eighths).is_some());
        let at = usize::try_from(col - first - skip).ok();
        let ch = at.and_then(|i| self.label.get(i)).copied().unwrap_or(' ');
        (ch.to_string(), self.body)
    }
}

fn draw_clip(buf: &mut Buffer, row: Row, clip: &ClipView, colour: Color) {
    let (lanes, top) = (row.lanes, row.top);
    let cells = ClipCells::new(clip, colour);
    for col in clip.start_eighths / 8..(clip.end_eighths + 7) / 8 {
        let (symbol, style) = cells.cell(col);
        let at = u16::try_from(col).ok().and_then(|c| lanes.at(c, top));
        if let Some((x, y)) = at {
            let cell = &mut buf[(x, y)];
            cell.set_symbol(&symbol);
            cell.set_style(style);
        }
    }
    draw_preview(buf, row, clip, colour);
}

/// The clip's braille preview under its block.
fn draw_preview(buf: &mut Buffer, row: Row, clip: &ClipView, colour: Color) {
    let (lanes, y) = (row.lanes, row.top + 1);
    let fg = if clip.muted { Color::Gray } else { colour };
    let first = clip.start_eighths / 8;
    for (i, mask) in clip.preview.iter().enumerate() {
        let col = first + i32::try_from(i).unwrap_or(0);
        let Some(glyph) = char::from_u32(BRAILLE_BASE + u32::from(*mask)).filter(|_| *mask != 0)
        else {
            continue;
        };
        let at = u16::try_from(col).ok().and_then(|c| lanes.at(c, y));
        if let Some((x, y)) = at {
            let cell = &mut buf[(x, y)];
            cell.set_char(glyph);
            cell.set_style(Style::new().fg(fg));
        }
    }
}

/// The playhead column and the cursor cell in reverse video.
fn mark_playhead_and_cursor(buf: &mut Buffer, lanes: &Lanes, arr: &ArrangementView) {
    let shown = usize::from(lanes.rows).min(arr.tracks.len());
    for row in 0..u16::try_from(shown).unwrap_or(0) {
        for y in [lanes.y + row * TRACK_ROWS, lanes.y + row * TRACK_ROWS + 1] {
            let on_cursor_row = arr.cursor_row == arr.row_top + usize::from(row);
            let playhead = arr.playhead_col.and_then(|c| lanes.at(c, y));
            if let Some((x, y)) = playhead {
                buf[(x, y)].modifier.insert(Modifier::REVERSED);
            }
            let cursor = arr
                .cursor_col
                .filter(|_| on_cursor_row)
                .and_then(|c| lanes.at(c, y));
            if let Some((x, y)) = cursor {
                buf[(x, y)]
                    .modifier
                    .insert(Modifier::REVERSED | Modifier::BOLD);
            }
        }
    }
}
