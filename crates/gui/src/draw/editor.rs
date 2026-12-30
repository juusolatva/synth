//! The effect editor: a panel with the parameters of one insert, right of the
//! Mixer's master or over the plots of the Instrument screen's Channel page.

use app_core::{
    CLOSE_MARK, CellRect, EditorGeom, InsertEditorView, LABEL_CHARS, MixerView, VALUE_CHARS,
};

use super::{param_row, pen::Pen, theme};

/// The Mixer's panel inside `area`, the screen's block, if the editor is open
/// and has room. It stops above the detail line.
fn beside_master(area: CellRect, mixer: &MixerView) -> Option<CellRect> {
    let layout = &mixer.layout;
    let x = area.x + layout.origin.0 + layout.editor_x?;
    let right = area.x + area.w.saturating_sub(1);
    let height = layout.rows.meter_top + layout.rows.meter_rows;
    (x < right).then(|| CellRect::new(x, area.y + 1, layout.editor_width.min(right - x), height))
}

/// The Mixer's editor, if it is open.
pub(super) fn draw(pen: &Pen, area: CellRect, mixer: &MixerView) {
    if let (Some(editor), Some(cells)) = (&mixer.editor, beside_master(area, mixer)) {
        panel(pen, &EditorGeom::new(cells, editor), editor);
    }
}

/// The editor where `geom` has it.
pub(super) fn panel(pen: &Pen, geom: &EditorGeom, editor: &InsertEditorView) {
    let cells = geom.panel();
    // The Channel page says `bypassed` on a line of its own.
    let flag = if editor.bypassed && editor.state.is_none() {
        "  [bypassed]"
    } else {
        ""
    };
    pen.fill(cells, theme::BACKGROUND);
    pen.panel(cells, &format!("{}{flag}", editor.title));
    if let Some(close) = geom.close() {
        pen.fill(close, theme::PANEL);
        pen.line(close, CLOSE_MARK, theme::BRIGHT);
    }
    if let (Some(state), Some(line)) = (editor.state, geom.state_line()) {
        let text = format!("{:<LABEL_CHARS$} {state:>VALUE_CHARS$}", "state");
        pen.line(line, &text, theme::BRIGHT);
    }
    draw_rows(pen, geom, editor);
    let inner = cells.inner();
    if let Some(entry) = &editor.entry {
        let last = inner.y + inner.h.saturating_sub(1);
        pen.typed(CellRect::new(inner.x, last, inner.w, 1), entry, "");
    }
}

/// The parameters in view and, above them, the sidechain key.
fn draw_rows(pen: &Pen, geom: &EditorGeom, editor: &InsertEditorView) {
    let inner = geom.panel().inner();
    let line = |y: u16| CellRect::new(inner.x, y, inner.w, 1);
    // The rows that take clicks are the rows to draw on.
    let mut rows = (inner.y..inner.y + inner.h)
        .filter_map(|y| geom.row_cell((inner.x, y)).map(|(index, _)| (y, index)))
        .peekable();
    if let (Some(key), Some((first, _))) = (&editor.key, rows.peek()) {
        pen.line(line(first - 1), &format!("key: {key}"), theme::CYAN);
    }
    for (y, index) in rows {
        param_row::draw(pen, line(y), &editor.rows[index], index == editor.selected);
    }
}
