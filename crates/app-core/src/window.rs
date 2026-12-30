//! What a window needs beyond a terminal (PLAN.md 6.8): the shape of the mouse
//! pointer, and texts that do not name terminal things.

use crate::app::App;
use crate::drag::DragKind;
use crate::geom_roll::RollGeom;
use crate::hit::{ClipPart, NotePart, Target};
use crate::hit_arr::hit_arr;
use crate::hit_roll::hit_roll;
use crate::spot::Spot;
use crate::view::{HelpGroup, ViewSnapshot};

/// What the mouse pointer looks like.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PointerShape {
    #[default]
    Arrow,
    /// Over something that is dragged sideways by its edge: the end of a note
    /// or a clip, or a loop marker.
    ResizeSideways,
}

/// Rows of the help that are not true in a window, by their first column, and
/// what they say there; `None` leaves the row out.
const WINDOW_ROWS: [(&str, Option<&str>); 5] = [
    (":mouse on", Some("use the mouse")),
    (":mouse off", Some("ignore the mouse")),
    (":mouse [on|off]", Some("Use or ignore the mouse")),
    // What some terminals do.
    ("capture off", None),
    ("AltGr", None),
];

/// The help `groups` as a window shows them.
pub(crate) fn reword(groups: &mut [HelpGroup]) {
    let row = |chords: &str| WINDOW_ROWS.iter().find(|(name, _)| *name == chords);
    for group in groups {
        group
            .entries
            .retain(|e| row(&e.chords).is_none_or(|(_, text)| text.is_some()));
        for entry in &mut group.entries {
            if let Some((_, Some(text))) = row(&entry.chords) {
                entry.description = text;
            }
        }
    }
}

impl App {
    /// Tells the app that its frontend is a window. It then words its texts
    /// for one and gives its curves more points.
    pub fn set_in_window(&mut self) {
        self.ui.in_window = true;
    }

    /// The shape of the pointer at `spot` of the drawn `view`. While a drag is
    /// open it is the drag's, wherever the pointer is.
    #[must_use]
    pub fn pointer_shape(&self, view: &ViewSnapshot, spot: Spot) -> PointerShape {
        if !self.pointer_active() {
            return PointerShape::Arrow;
        }
        let resizes = match self.ui.drag.as_ref().map(|d| d.kind) {
            Some(kind) => matches!(
                kind,
                DragKind::ClipResize(_) | DragKind::NoteResize(_) | DragKind::LoopMarker(_)
            ),
            None => self.is_edge(view, spot),
        };
        if resizes {
            PointerShape::ResizeSideways
        } else {
            PointerShape::Arrow
        }
    }

    /// Whether a press at `spot` would take an edge that moves sideways.
    fn is_edge(&self, view: &ViewSnapshot, spot: Spot) -> bool {
        let target = if let Some(arr) = &view.arrangement {
            hit_arr(&self.arr_geom(), arr, spot)
        } else if view.instrument.is_none() && view.mixer.is_none() {
            let viewport = &self.ui.viewport;
            let geom = RollGeom::new(viewport.body, viewport.lane_rows);
            hit_roll(&geom, &view.roll, spot)
        } else {
            None
        };
        matches!(
            target,
            Some(
                Target::ArrClip {
                    part: ClipPart::End,
                    ..
                } | Target::ArrLoopMarker(_)
                    | Target::RollNote {
                        part: NotePart::End,
                        ..
                    }
            )
        )
    }
}
