//! Hit-test of the Mixer screen: the absolute cell is turned into an offset
//! from the layout's origin (`body` plus [`MixerLayout::origin`], as the
//! renderer does) and [`MixerLayout::hit`] inverts the drawing.

use project::ids::StripId;

use crate::geom::{CellPos, CellRect};
use crate::hit::Target;
use crate::mixer_layout::MixerSlot;
use crate::mixer_view::MixerView;

/// The strip a slot names.
fn strip_id(view: &MixerView, slot: MixerSlot) -> Option<StripId> {
    match slot {
        MixerSlot::Master => Some(view.master.id),
        MixerSlot::Strip(i) => view.strips.get(i).map(|s| s.id),
    }
}

/// The strip the insert editor belongs to: the cursor strip.
fn cursor_strip(view: &MixerView) -> StripId {
    view.strips
        .iter()
        .chain(std::iter::once(&view.master))
        .find(|s| s.selected)
        .map_or(view.master.id, |s| s.id)
}

/// What the absolute cell `cell` is over in the Mixer drawn in `body` (the
/// screen's block, border included), or `None` outside the drawn parts.
#[must_use]
pub fn hit_mixer(body: CellRect, view: &MixerView, cell: (u16, u16)) -> Option<Target> {
    // Nothing is drawn on the border: the strips and the editor panel are
    // clipped to the block's interior.
    let inner = body.inner();
    if !inner.contains(cell.0, cell.1) {
        return None;
    }
    let layout = &view.layout;
    let (x0, y0) = layout.absolute_origin(body);
    let (x, y) = (cell.0.checked_sub(x0)?, cell.1.checked_sub(y0)?);
    let found = layout.hit(CellPos::new(x, y), view.strips.len())?;
    let strip = match found.slot {
        Some(slot) => strip_id(view, slot)?,
        None => cursor_strip(view),
    };
    Some(Target::Mixer {
        strip,
        hit: found.hit,
    })
}
