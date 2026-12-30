//! Hit-test of the Pattern screen: a pure function of the geometry, the view
//! model the screen draws from and one absolute cell.

use project::timing::Tick;

use crate::geom_roll::RollGeom;
use crate::hit::{NotePart, Target};
use crate::spot::{Extent, Spot, UNITS};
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

/// Where a note is drawn, in units from the left edge of the grid.
fn extent(view: &RollView, note: &RollNote) -> Extent {
    let units = |tick: Tick| (tick - view.scroll_tick) * UNITS / view.ticks_per_col.max(1);
    Extent {
        from: units(note.start_ticks),
        to: units(note.end_ticks),
        has_end: !note.cut_right,
    }
}

/// The note drawn at `x`, else the one too narrow to aim at just before it, and
/// its part there.
fn note_at_place(view: &RollView, x: i64, pitch: u8) -> Option<(&RollNote, NotePart)> {
    let last = |hit: fn(Extent, i64) -> bool| {
        let notes = view.notes.iter().filter(|n| n.pitch == pitch);
        notes
            .filter(|n| hit(extent(view, n), x))
            .max_by_key(|n| n.start_ticks)
    };
    let note = last(Extent::holds).or_else(|| last(Extent::is_near))?;
    let is_end = extent(view, note).is_end(x);
    Some((
        note,
        if is_end {
            NotePart::End
        } else {
            NotePart::Body
        },
    ))
}

/// What the absolute cell or spot `at` is over, or `None` outside the drawn
/// grid: the key gutter, the ruler, the lane, the blank past the pattern's
/// end and a song without a pattern.
#[must_use]
pub fn hit_roll(geom: &RollGeom, view: &RollView, at: impl Into<Spot>) -> Option<Target> {
    view.pattern_name.as_ref()?;
    let at = at.into();
    let (dx, dy) = geom.grid_cell(at.col, at.row)?;
    if dx >= view.cols || dy >= u16::from(view.rows) {
        return None;
    }
    // Below the last row there is nothing.
    let pitch = view.row_list.get(usize::from(dy))?.pitch;
    let tick = col_tick(view, dx);
    // Hits of the drum grid are drawn as whole columns.
    let place = at.x().filter(|_| view.drum.is_none());
    let note = match place {
        Some(x) => note_at_place(view, x - i64::from(geom.grid().x) * UNITS, pitch),
        None => note_at(view, dx, pitch).map(|note| (note, note_part(note, dx))),
    };
    if let Some((note, part)) = note {
        return Some(Target::RollNote {
            id: note.id,
            part,
            pitch,
            tick,
        });
    }
    // The blank from the pattern's end on is not a cell.
    (tick < view.length_ticks).then_some(Target::RollCell { tick, pitch })
}
