//! Hit-test of the Pattern screen: a pure function of the geometry, the view
//! model the screen draws from and one absolute cell.

use project::timing::Tick;

use crate::geom_roll::RollGeom;
use crate::hit::{NotePart, Target};
use crate::view_roll::{RollNote, RollView};

/// The tick where window column `col` starts.
fn col_tick(view: &RollView, col: u16) -> Tick {
    view.scroll_tick + Tick::from(col) * view.ticks_per_col
}

/// The note drawn at `(col, pitch)`. Of several the one that starts last,
/// like `roll_math::note_under` (the view holds no note that starts at or
/// after the pattern end).
fn note_at(view: &RollView, col: u16, pitch: u8) -> Option<&RollNote> {
    view.notes
        .iter()
        .filter(|n| n.pitch == pitch && (n.col..n.col + n.width_cols).contains(&col))
        .max_by_key(|n| n.start_ticks)
}

/// Whether `col` is the note's last cell and the note has a visible end:
/// only a note two or more columns wide has a resize zone.
fn is_end_cell(note: &RollNote, col: u16) -> bool {
    let last = col + 1 == note.col + note.width_cols;
    let has_end = note.width_cols >= 2 && !note.cut_right;
    last && has_end
}

fn note_part(note: &RollNote, col: u16) -> NotePart {
    if is_end_cell(note, col) {
        NotePart::End
    } else {
        NotePart::Body
    }
}

/// What the absolute cell `(col, row)` is over, or `None` outside the drawn
/// grid: the key gutter, the ruler, the lane, the blank past the pattern's
/// end and a song without a pattern.
#[must_use]
pub fn hit_roll(geom: &RollGeom, view: &RollView, cell: (u16, u16)) -> Option<Target> {
    view.pattern_name.as_ref()?;
    let (dx, dy) = geom.grid_cell(cell.0, cell.1)?;
    if dx >= view.cols || dy >= u16::from(view.rows) {
        return None;
    }
    let pitch = u8::try_from(i32::from(view.pitch_top) - i32::from(dy))
        .ok()
        .filter(|p| *p <= 127)?;
    let tick = col_tick(view, dx);
    if let Some(note) = note_at(view, dx, pitch) {
        return Some(Target::RollNote {
            id: note.id,
            part: note_part(note, dx),
            pitch,
            tick,
        });
    }
    // The blank from the pattern's end on is not a cell.
    (tick < view.length_ticks).then_some(Target::RollCell { tick, pitch })
}
