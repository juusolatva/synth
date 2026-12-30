//! The Instrument screen: the header, the list of the Sound or the Channel
//! page with the plots or the effect editor beside it, and the Mod page.

use app_core::{
    CellRect, ChannelRowView, ChannelView, InstGeom, InstPage, InstrumentView, PAD_ARROWS,
    PadHeader, ViewSnapshot, note_name,
};
use eframe::egui::Color32;

use super::param_row::{self, Texts};
use super::{editor, matrix, pen::Pen, plot, theme};

pub(super) fn draw(pen: &Pen, area: CellRect, view: &ViewSnapshot) {
    let Some(inst) = &view.instrument else {
        return;
    };
    let geom = InstGeom::new(area);
    draw_header(pen, &geom, inst, view.roll.cursor.pitch);
    if let Some(page) = &inst.matrix {
        let table = geom.matrix();
        pen.panel(table.panel(), "");
        matrix::draw(pen, &table, page);
    } else {
        pen.panel(geom.list(), "");
        draw_list(pen, geom.inner(), inst);
        match &inst.editor {
            Some(open) => editor::panel(pen, &geom.editor(open), open),
            None => plot::draw(pen, geom.plots(), inst),
        }
    }
    draw_page_names(pen, &geom, inst);
}

/// The sound (a patch and its track, or a drum pad and its kit) with its
/// channel's marks, the audition and the shared note.
fn draw_header(pen: &Pen, geom: &InstGeom, inst: &InstrumentView, cursor_pitch: u8) {
    let row = geom.header();
    let lead = match inst.pad {
        Some(_) => PAD_ARROWS.len() as u16,
        None => 1,
    };
    if inst.pad.is_some() {
        pen.line(geom.pad_arrow(false), "<", theme::CYAN);
        pen.line(geom.pad_arrow(true), ">", theme::CYAN);
    }
    let marks: String = inst.marks.iter().map(|m| format!("  {m}")).collect();
    let (what, owner, notes) = match &inst.pad {
        Some(pad) => (
            "pad ",
            pad_owner(pad),
            // The header of a pad is long: what is shared goes first, so that
            // it is not cut off. The pad's note is in the header already.
            [shared(inst), auditioned(inst)],
        ),
        None => {
            let pitch = || format!("AUD pitch {}", note_name(cursor_pitch));
            (
                "",
                format!("  track {} (from Pattern)", inst.track_name),
                [auditioned(inst).or_else(|| Some(pitch())), shared(inst)],
            )
        }
    };
    let notes: String = notes
        .into_iter()
        .flatten()
        .map(|n| format!("  {n}"))
        .collect();
    let spans: [(&str, Color32); 5] = [
        (what, theme::TEXT),
        (&inst.patch_name, theme::BRIGHT),
        (&marks, theme::YELLOW),
        (&owner, theme::TEXT),
        (&notes, theme::DIM),
    ];
    let rest = CellRect::new(row.x + lead, row.y, row.w.saturating_sub(lead), row.h);
    pen.spans(rest, &spans);
}

fn pad_owner(pad: &PadHeader) -> String {
    format!(
        "  (note {}, {} of {})  kit {}",
        pad.note, pad.number, pad.pads, pad.kit_name
    )
}

/// The note that sounds from an audition.
fn auditioned(inst: &InstrumentView) -> Option<String> {
    let note = note_name(inst.audition?);
    Some(format!("AUD {note} (gate {} ms)", inst.gate_ms))
}

fn shared(inst: &InstrumentView) -> Option<String> {
    let tracks = inst.shared_by_tracks;
    (tracks > 1).then(|| format!("shared by {tracks} tracks"))
}

/// The three pages in the border of the list, the shown one lit. The channel
/// has a `*` when it is not at its default.
fn draw_page_names(pen: &Pen, geom: &InstGeom, inst: &InstrumentView) {
    for page in InstPage::ALL {
        let name = match page {
            InstPage::Sound => " Sound",
            InstPage::Mod => " Mod",
            InstPage::Channel if inst.channel_changed => " Channel*",
            InstPage::Channel => " Channel",
        };
        let cells = geom.page_name(page);
        let (back, colour) = if inst.page == page {
            (theme::TAB, theme::BRIGHT)
        } else {
            (theme::PANEL, theme::DIM)
        };
        pen.fill(cells, back);
        pen.line(cells, name, colour);
    }
}

fn draw_list(pen: &Pen, inner: CellRect, inst: &InstrumentView) {
    let lines = (inner.y..inner.y + inner.h).map(|y| CellRect::new(inner.x, y, inner.w, 1));
    if let Some(channel) = &inst.channel {
        let rows = channel.rows.iter().enumerate().skip(channel.first);
        for (cells, (index, row)) in lines.zip(rows) {
            let state = RowState::of(channel, index, inst.editor.is_some());
            draw_channel_row(pen, cells, row, state);
        }
    } else {
        let rows = inst.rows.iter().enumerate().skip(inst.first);
        for (cells, (index, row)) in lines.zip(rows) {
            param_row::draw(pen, cells, row, index == inst.selected);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowState {
    Plain,
    /// The keys work on it.
    Selected,
    /// The effect in the editor, which has the keys.
    Edited,
}

impl RowState {
    fn of(channel: &ChannelView, index: usize, editing: bool) -> Self {
        match (index == channel.selected, editing) {
            (false, _) => Self::Plain,
            (true, false) => Self::Selected,
            (true, true) => Self::Edited,
        }
    }
}

fn draw_channel_row(pen: &Pen, cells: CellRect, row: &ChannelRowView, state: RowState) {
    if row.header {
        param_row::header(pen, cells, &row.label);
        return;
    }
    let colour = match state {
        RowState::Selected => {
            pen.fill(cells, theme::TAB);
            theme::BRIGHT
        }
        RowState::Edited => {
            pen.outline(pen.grid().rect(cells), 1.0, theme::CYAN);
            theme::BRIGHT
        }
        // A note, which cannot be selected.
        RowState::Plain if row.row.is_none() => theme::DIM,
        RowState::Plain => theme::TEXT,
    };
    // A row with no value keeps its whole text.
    if row.value_text.is_empty() {
        pen.line(cells, &row.label, colour);
        return;
    }
    let columns = Texts {
        label: &row.label,
        value: &row.value_text,
        colour,
    };
    param_row::texts(pen, cells, &columns);
    if let Some(fill) = row.fill {
        param_row::bar(pen, cells, fill);
    }
    if row.removable {
        param_row::tail(pen, cells, "x", theme::RED);
    }
}
