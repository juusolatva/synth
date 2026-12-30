//! Overlays: the pickers, the help and the questions.

use app_core::{CellPos, CellRect, HELP_GUTTER, HelpGroup, HelpView, PickerView, QuestionView};

use super::{pen::Pen, theme};

/// The width of a question, in cells.
const QUESTION_COLS: u16 = 72;

pub(super) fn picker(pen: &Pen, picker: &PickerView) {
    let geom = picker.geom(pen.grid().area());
    pen.fill(geom.rect, theme::BACKGROUND);
    pen.panel(
        geom.rect,
        &format!("{}  enter:choose esc:cancel", picker.title),
    );
    let inner = geom.rect.inner();
    for (y, i) in (inner.y..).zip(geom.shown()) {
        let row = CellRect::new(inner.x, y, inner.w, 1);
        let selected = i == picker.selected;
        if selected {
            pen.fill(row, theme::TAB);
        }
        let detail = picker.details.get(i).map_or("", String::as_str);
        let width = u16::try_from(detail.chars().count()).unwrap_or(u16::MAX);
        let detail_col = inner.w.saturating_sub(width.saturating_add(1));
        let end = CellRect::new(inner.x + detail_col, y, inner.w - detail_col, 1);
        pen.line(end, detail, theme::DIM);
        let name_cells = CellRect::new(inner.x + 1, y, detail_col.saturating_sub(2), 1);
        let name = picker.items.get(i).map_or("", String::as_str);
        let colour = if selected { theme::BRIGHT } else { theme::TEXT };
        pen.line(name_cells, name, colour);
    }
}

/// A question, as tall as its wrapped lines. What does not fit is cut off
/// above the keys.
pub(super) fn question(pen: &Pen, question: &QuestionView) {
    let grid = pen.grid();
    let cols = QUESTION_COLS.min(grid.cols).saturating_sub(4);
    let rows = |text: &str| pen.paragraph_rows(cols, text);
    let body: u16 = question.lines.iter().map(|line| rows(line)).sum();
    let keys = rows(question.keys);
    let area = grid.centred(cols + 4, body.saturating_add(keys + 2));
    pen.fill(area, theme::BACKGROUND);
    pen.panel(area, &question.title);
    let inner = area.inner();
    let keys_y = (inner.y + inner.h).saturating_sub(keys);
    let mut y = inner.y;
    for line in &question.lines {
        if y + rows(line) > keys_y {
            break;
        }
        y += pen.paragraph(CellPos::new(inner.x + 1, y), cols, line);
    }
    pen.paragraph(CellPos::new(inner.x + 1, keys_y), cols, question.keys);
}

/// The open page: its lines, shared out over its columns, from the row it is
/// scrolled to.
pub(super) fn help(pen: &Pen, help: &HelpView) {
    let area = pen.grid().help();
    pen.fill(area, theme::BACKGROUND);
    pen.panel(area, &help.title());
    let inner = area.inner();
    let count = u16::try_from(help.columns.len()).unwrap_or(1).max(1);
    let width = inner.w / count;
    let mut lines = help.groups.iter().flat_map(help_lines);
    for (x, lines_here) in (inner.x..)
        .step_by(usize::from(width.max(1)))
        .zip(&help.columns)
    {
        let column = lines.by_ref().take(*lines_here).collect::<Vec<_>>();
        for (y, line) in (inner.y..inner.y + inner.h).zip(column.iter().skip(help.first)) {
            let row = CellRect::new(x, y, width.saturating_sub(HELP_GUTTER), 1);
            line.draw(pen, row);
        }
    }
}

enum HelpLine {
    Heading(String),
    /// The chords, their width in the group and the description.
    Entry(String, u16, &'static str),
}

impl HelpLine {
    fn draw(&self, pen: &Pen, row: CellRect) {
        match self {
            Self::Heading(title) => pen.line(row, title, theme::YELLOW),
            Self::Entry(chords, width, description) => {
                // A page with long chords must leave room for the words.
                let width = (*width).min(row.w / 2);
                let chord = CellRect::new(row.x + 1, row.y, width, 1);
                pen.line(chord, chords, theme::CYAN);
                let at = width + 2;
                let rest = CellRect::new(row.x + at, row.y, row.w.saturating_sub(at), 1);
                pen.line(rest, description, theme::TEXT);
            }
        }
    }
}

/// The heading of `group`, then its entries.
fn help_lines(group: &HelpGroup) -> Vec<HelpLine> {
    let chords: Vec<String> = group.entries.iter().map(|e| e.short_chords()).collect();
    let widest = chords.iter().map(|c| c.chars().count()).max().unwrap_or(0);
    let width = u16::try_from(widest).unwrap_or(u16::MAX);
    let entries = chords
        .into_iter()
        .zip(&group.entries)
        .map(|(chord, entry)| HelpLine::Entry(chord, width, entry.description));
    std::iter::once(HelpLine::Heading(group.title()))
        .chain(entries)
        .collect()
}
