//! The effect editor: a panel right of the master with the parameters of one
//! insert.

use app_core::{
    BAR_CELLS, CellRect, EditorGeom, InsertEditorView, LABEL_CHARS, MixerView, ParamRowView,
    VALUE_CHARS,
};

use super::{pen::Pen, theme};

/// The columns of a parameter's row, as app-core hit-tests its bar.
const VALUE_COL: u16 = LABEL_CHARS as u16 + 1;
const BAR_COL: u16 = VALUE_COL + VALUE_CHARS as u16 + 1;
const MARK_COL: u16 = BAR_COL + BAR_CELLS as u16 + 1;

/// The panel inside `area`, the screen's block, if the editor is open and has
/// room. It stops above the detail line.
fn panel(area: CellRect, mixer: &MixerView) -> Option<CellRect> {
    let layout = &mixer.layout;
    let x = area.x + layout.origin.0 + layout.editor_x?;
    let right = area.x + area.w.saturating_sub(1);
    let height = layout.rows.meter_top + layout.rows.meter_rows;
    (x < right).then(|| CellRect::new(x, area.y + 1, layout.editor_width.min(right - x), height))
}

pub(super) fn draw(pen: &Pen, area: CellRect, mixer: &MixerView) {
    let (Some(editor), Some(cells)) = (&mixer.editor, panel(area, mixer)) else {
        return;
    };
    let flag = if editor.bypassed { "  [bypassed]" } else { "" };
    pen.fill(cells, theme::BACKGROUND);
    pen.panel(cells, &format!("{}{flag}", editor.title));
    let inner = cells.inner();
    let line = |y: u16| CellRect::new(inner.x, inner.y + y, inner.w, 1);
    if let Some(key) = &editor.key {
        pen.line(line(0), &format!("key: {key}"), theme::CYAN);
    }
    draw_rows(pen, &EditorGeom::new(cells, editor), editor);
    if let Some(entry) = &editor.entry {
        pen.typed(line(inner.h.saturating_sub(1)), entry, "");
    }
}

fn draw_rows(pen: &Pen, geom: &EditorGeom, editor: &InsertEditorView) {
    let inner = geom.panel().inner();
    let visible = geom.visible();
    // The rows that take clicks are the rows to draw on.
    let rows = (inner.y..inner.y + inner.h)
        .filter_map(|y| geom.row_cell((inner.x, y)).map(|(index, _)| (y, index)));
    for (y, index) in rows.filter(|(_, index)| visible.contains(index)) {
        let cells = CellRect::new(inner.x, y, inner.w, 1);
        draw_row(pen, cells, &editor.rows[index], index == editor.selected);
    }
}

fn draw_row(pen: &Pen, cells: CellRect, row: &ParamRowView, selected: bool) {
    let at = |col: u16, width: usize| {
        let width = u16::try_from(width).unwrap_or(u16::MAX);
        let room = cells.w.saturating_sub(col);
        CellRect::new(cells.x + col, cells.y, width.min(room), 1)
    };
    if row.header {
        pen.line(cells, &row.label, theme::CYAN);
        return;
    }
    if selected {
        pen.fill(cells, theme::TAB);
    }
    let colour = if selected || !row.is_default {
        theme::BRIGHT
    } else {
        theme::TEXT
    };
    pen.line(at(0, LABEL_CHARS), &row.label, colour);
    let value = format!("{:>VALUE_CHARS$.VALUE_CHARS$}", row.value_text);
    pen.line(at(VALUE_COL, VALUE_CHARS), &value, colour);
    pen.bar(at(BAR_COL, BAR_CELLS), row.fill);
    if let Some(mark) = row.mark {
        pen.line(at(MARK_COL, 1), "A", theme::mark(mark));
    }
}
