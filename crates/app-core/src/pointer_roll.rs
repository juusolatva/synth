//! Pattern pointer gestures (PLAN.md 6.7, M12b S5): a press on a grid cell
//! places the cursor, a double click adds a note, a press on a note puts the
//! cursor on it and a right press deletes it. Dragging (move, resize,
//! rectangle select) arrives with S6.
//!
//! Every gesture ends in what the keys do: `snap_floor` cursor placement as
//! `h j k l` land, `note_add` as `Enter`, a note removal as `x`.

use project::edit::Edit;
use project::ids::NoteId;
use project::timing::{Tick, snap_floor};

use crate::app::App;
use crate::drag::DragKind;
use crate::geom_roll::RollGeom;
use crate::hit::Target;
use crate::hit_roll::hit_roll;
use crate::keymap::Mode;
use crate::pointer::{Button, Pointer};

impl App {
    /// What the pointer's cell is over on the Pattern screen, hit against the
    /// view the screen draws.
    fn roll_target(&self, pointer: Pointer) -> Option<Target> {
        let viewport = &self.ui.viewport;
        let geom = RollGeom::new(viewport.body, viewport.lane_rows);
        hit_roll(&geom, &self.roll_view(), (pointer.col, pointer.row))
    }

    /// A press on the Pattern screen. None of its gestures is a drag yet.
    pub(crate) fn roll_press(
        &mut self,
        pointer: Pointer,
        button: Button,
        double: bool,
    ) -> Option<DragKind> {
        match (button, self.roll_target(pointer)?) {
            (Button::Left, Target::RollCell { tick, pitch }) => {
                self.roll_leave_selection();
                self.roll_set_cursor(tick, pitch);
                if double {
                    self.roll_add_note_at_cursor();
                }
            }
            (Button::Left, Target::RollNote { id, pitch, .. }) => {
                self.roll_leave_selection();
                self.roll_cursor_on_note(id, pitch);
            }
            (Button::Right, Target::RollNote { id, pitch, .. }) => {
                self.roll_leave_selection();
                self.roll_cursor_on_note(id, pitch);
                self.roll_delete_note(id);
            }
            _ => {}
        }
        None
    }

    /// A press acts on the grid, not on a selection or the velocity lane:
    /// leaves Visual and lane focus without scrolling (the cell was just seen
    /// on screen).
    fn roll_leave_selection(&mut self) {
        if self.ui.mode == Mode::Visual {
            self.ui.mode = Mode::Normal;
        }
        let roll = &mut self.ui.roll;
        roll.lane_focus = false;
        roll.anchor = None;
        roll.selected = None;
    }

    /// Puts the cursor on `(snap_floor(tick), pitch)`, without scrolling.
    pub(crate) fn roll_set_cursor(&mut self, tick: Tick, pitch: u8) {
        let last = self.last_cursor_tick().max(0);
        let roll = &mut self.ui.roll;
        roll.cursor_tick = snap_floor(tick, roll.snap_ticks()).clamp(0, last);
        roll.cursor_pitch = pitch.min(127);
        roll.selected = None;
    }

    /// Puts the cursor on the start of note `id` (exactly, even off the snap
    /// grid, so the note is under the cursor).
    fn roll_cursor_on_note(&mut self, id: NoteId, pitch: u8) {
        let start = self
            .edited_pattern()
            .and_then(|p| p.notes.iter().find(|n| n.id == id))
            .map(|n| n.start);
        let Some(start) = start else {
            return;
        };
        self.ui.roll.cursor_tick = start;
        self.ui.roll.cursor_pitch = pitch.min(127);
        self.ui.roll.selected = None;
    }

    /// The double click on an empty cell: a note of one snap, as `Enter`.
    /// Nothing when a note already sits under the cursor (the keys would
    /// remove it, and deleting is the right button's gesture).
    fn roll_add_note_at_cursor(&mut self) {
        if let Some(pattern) = self
            .ui
            .pattern
            .filter(|_| self.note_under_cursor().is_none())
        {
            self.note_add(pattern);
        }
    }

    /// Removes note `id`, as `x` on it.
    fn roll_delete_note(&mut self, id: NoteId) {
        if let Some(pattern) = self.ui.pattern {
            self.edit("Delete note", Edit::RemoveNote { pattern, id }, None);
        }
    }
}
