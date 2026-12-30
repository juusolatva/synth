//! Hit-test of the Mixer screen: the absolute cell is turned into an offset
//! from the layout's origin (`body` plus [`MixerLayout::origin`], as the
//! renderer does) and [`MixerLayout::hit`] inverts the drawing.

use project::ids::StripId;

use crate::geom::{CellPos, CellRect};
use crate::hit::Target;
use crate::mixer_layout::{MixerCell, MixerHit, MixerSlot};
use crate::mixer_view::MixerView;
use crate::spot::{Spot, UNITS};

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

/// The fader whose cap is beside `at`, an offset from the layout's origin and
/// its height there in units: a cap is only one cell wide, so a pointer finer
/// than a cell also takes it from the blank cells next to it.
fn beside_cap(view: &MixerView, at: CellPos, y: i64) -> Option<MixerCell> {
    let layout = &view.layout;
    let strips = view.strips.len();
    let next = [at.x.checked_sub(1), at.x.checked_add(1)];
    next.into_iter().flatten().find_map(|x| {
        let found = layout.hit(CellPos::new(x, at.y), strips)?;
        let strip = match (found.slot?, found.hit) {
            (MixerSlot::Master, MixerHit::Fader(_)) => &view.master,
            (MixerSlot::Strip(i), MixerHit::Fader(_)) => view.strips.get(i)?,
            _ => return None,
        };
        let top = i64::from(layout.rows.meter_top + 1) * UNITS;
        let height = f32::from(layout.fader_rows()) * UNITS as f32;
        let cap = top + ((1.0 - strip.fader_fill.clamp(0.0, 1.0)) * height) as i64;
        ((y - cap).abs() <= UNITS / 2).then_some(found)
    })
}

/// What the absolute cell or spot `at` is over in the Mixer drawn in `body` (the
/// screen's block, border included), or `None` outside the drawn parts.
#[must_use]
pub fn hit_mixer(body: CellRect, view: &MixerView, at: impl Into<Spot>) -> Option<Target> {
    let at = at.into();
    let cell = at.cell();
    // Nothing is drawn on the border: the strips and the editor panel are
    // clipped to the block's interior.
    let inner = body.inner();
    if !inner.contains(cell.0, cell.1) {
        return None;
    }
    let layout = &view.layout;
    let (x0, y0) = layout.absolute_origin(body);
    let (x, y) = (cell.0.checked_sub(x0)?, cell.1.checked_sub(y0)?);
    let pos = CellPos::new(x, y);
    let found = layout.hit(pos, view.strips.len()).or_else(|| {
        let height = at.y()? - i64::from(y0) * UNITS;
        beside_cap(view, pos, height)
    })?;
    let strip = match found.slot {
        Some(slot) => strip_id(view, slot)?,
        None => cursor_strip(view),
    };
    Some(Target::Mixer {
        strip,
        hit: found.hit,
    })
}
