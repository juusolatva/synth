//! Hit-test of the Instrument screen: a pure function of the geometry, the
//! view model the screen draws from and one absolute cell.

use crate::channel_page::ChannelRow;
use crate::channel_view::{ChannelRowView, ChannelView};
use crate::geom_inst::{EditorGeom, InstGeom, LABEL_CHARS, REMOVE_X, SEND_NAME_CHARS, VALUE_CHARS};
use crate::hit::{RowPart, Target};
use crate::hit_matrix::hit_matrix;
use crate::view::{InstPage, InstrumentView};

/// What the absolute cell is over: a pad arrow, a page name, a part of the
/// Mod page's table, of the effect editor or of a list row. `None` elsewhere: on section headers,
/// blank and note lines, the borders and the plots.
#[must_use]
pub fn hit_inst(geom: &InstGeom, view: &InstrumentView, cell: (u16, u16)) -> Option<Target> {
    if let Some(target) = hit_chrome(geom, view, cell) {
        return Some(target);
    }
    if view.matrix.is_some() {
        return hit_matrix(&geom.matrix(), cell);
    }
    if let Some(editor) = &view.editor {
        let editor = geom.editor(editor);
        if editor.panel().contains(cell.0, cell.1) {
            return hit_editor(&editor, cell);
        }
    }
    let (dy, dx) = geom.row_cell(cell.0, cell.1)?;
    match &view.channel {
        Some(channel) => hit_channel(channel, usize::from(dy), dx),
        None => hit_param(view, usize::from(dy), dx),
    }
}

/// The header's pad arrows and the page names in the list's border.
fn hit_chrome(geom: &InstGeom, view: &InstrumentView, (col, row): (u16, u16)) -> Option<Target> {
    let arrow = [false, true]
        .into_iter()
        .filter(|_| view.pad.is_some())
        .find(|&next| geom.pad_arrow(next).contains(col, row))
        .map(|next| Target::PadArrow { next });
    arrow.or_else(|| {
        InstPage::ALL
            .into_iter()
            .find(|&page| geom.page_name(page).contains(col, row))
            .map(|page| Target::PageName { page })
    })
}

fn hit_editor(editor: &EditorGeom, (col, row): (u16, u16)) -> Option<Target> {
    if editor.close().is_some_and(|r| r.contains(col, row)) {
        return Some(Target::EditorClose);
    }
    if editor.state_line().is_some_and(|r| r.contains(col, row)) {
        return Some(Target::EditorState);
    }
    let (index, dx) = editor.row_cell((col, row))?;
    Some(match InstGeom::bar_cell(dx) {
        Some(cell) => Target::EditorBar { index, cell },
        None => Target::EditorRow { index },
    })
}

/// A parameter row of the Sound page; its cells are counted without headers.
fn hit_param(view: &InstrumentView, dy: usize, dx: u16) -> Option<Target> {
    let at = view.first + dy;
    if view.rows.get(at)?.header {
        return None;
    }
    let index = view.rows[..at].iter().filter(|r| !r.header).count();
    Some(match InstGeom::bar_cell(dx) {
        Some(cell) => Target::ParamBar { index, cell },
        None => Target::ParamRow { index },
    })
}

fn hit_channel(channel: &ChannelView, dy: usize, dx: u16) -> Option<Target> {
    let view = channel.rows.get(channel.first + dy)?;
    let row = view.row?;
    Some(Target::ChannelRow {
        row,
        part: row_part(view, row, dx),
    })
}

/// The part of the Channel row `view` at its column `dx`.
fn row_part(view: &ChannelRowView, row: ChannelRow, dx: u16) -> RowPart {
    if let (Some(_), Some(cell)) = (view.fill, InstGeom::bar_cell(dx)) {
        return RowPart::Bar(cell);
    }
    if view.removable && dx == REMOVE_X {
        return RowPart::Remove;
    }
    let dx = usize::from(dx);
    let chars = view.value_text.chars().count();
    // The value is right-aligned after the label and a space.
    let value_end = LABEL_CHARS + 1 + VALUE_CHARS;
    let on_value = (value_end.saturating_sub(chars)..value_end).contains(&dx);
    let tap = SEND_NAME_CHARS + 1..view.label.chars().count();
    match row {
        ChannelRow::Insert(_) if on_value => RowPart::Bypass,
        ChannelRow::Send(_) if tap.contains(&dx) => RowPart::Tap,
        _ => RowPart::Body,
    }
}
