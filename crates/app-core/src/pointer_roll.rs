//! Pattern pointer gestures (PLAN.md 6.7, M12b S5): a press on a grid cell
//! places the cursor, a double click adds a note, a press on a note puts the
//! cursor on it and a right press deletes it (S5). A drag moves a note (or
//! the selection it belongs to), resizes it from its last cell, or, from an
//! empty cell, selects a rectangle (S6).
//!
//! Every gesture ends in what the keys do: `snap_floor` cursor placement as
//! `h j k l` land, `note_add` as `Enter`, a note removal as `x`, a move as
//! `Shift`-arrows, a resize as `<` and `>`, a rectangle as `v` and moves.
//! Drag targets are absolute: computed from the press, the pointer and a map
//! frozen at the press ([`RollMap`]; nothing scrolls during a drag), never
//! accumulated. A target that does not fit keeps the last valid position.

use project::edit::Edit;
use project::ids::{NoteId, PatternId};
use project::model::Note;
use project::timing::{Tick, snap_floor, snap_nearest};

use crate::app::App;
use crate::drag::DragKind;
use crate::geom::CellRect;
use crate::geom_roll::RollGeom;
use crate::hit::{NotePart, Target};
use crate::hit_roll::hit_roll;
use crate::keymap::Mode;
use crate::pointer::{Button, Pointer};
use crate::roll_math::{moved, placement_blocked, room_after};
use crate::row_map::RowMap;
use crate::spot::{Spot, TimeCols};

/// The Pattern grid and scroll, frozen at the press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RollMap {
    /// The cells the view shows, in absolute cells.
    grid: CellRect,
    scroll_tick: Tick,
    ticks_per_col: Tick,
    /// The rows' pitches and the index of the top one.
    rows: RowMap,
    top: usize,
    snap: Tick,
}

impl RollMap {
    /// The tick where the column under `col` starts; the pointer is clamped
    /// to the grid (no auto-scroll).
    fn tick_at(&self, col: u16) -> Tick {
        let last = self.grid.x + self.grid.w.saturating_sub(1);
        let dx = col.clamp(self.grid.x, last) - self.grid.x;
        self.scroll_tick + Tick::from(dx) * self.ticks_per_col
    }

    fn time(&self) -> TimeCols {
        TimeCols {
            cells: self.grid,
            ticks_per_col: self.ticks_per_col,
        }
    }

    /// The pitch under `row`, clamped to the shown rows.
    fn pitch_at(&self, row: u16) -> u8 {
        let last = self.grid.y + self.grid.h.saturating_sub(1);
        let dy = row.clamp(self.grid.y, last) - self.grid.y;
        self.rows.pitch(self.top.saturating_sub(usize::from(dy)))
    }
}

/// A note drag (move or resize), frozen at the press.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct NoteDrag {
    map: RollMap,
    pattern: PatternId,
    /// The note under the pointer at the press.
    grabbed: NoteId,
    /// The drag acts on the frozen selection, not on the grabbed note alone.
    selection: bool,
    /// The empty cell of the selection rectangle that was pressed, if no note
    /// was: a release there without a drag is a plain click.
    empty_cell: Option<(Tick, u8)>,
    /// The press and the pitch under its row.
    press: Spot,
    press_pitch: u8,
    start0: Tick,
    length0: Tick,
    /// The cursor and selection anchor at the press, which move with the
    /// notes.
    cursor0: (Tick, u8),
    anchor0: Option<(Tick, u8)>,
}

/// A rectangle selection drag, frozen at the press.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RectDrag {
    map: RollMap,
    /// The pressed cell: the drag is a selection once the pointer leaves it.
    press_cell: (u16, u16),
    /// The cursor cell at the press, the rectangle's fixed corner.
    anchor: (Tick, u8),
}

/// A selected note's length after a resize drag of `delta` ticks: at least
/// one snap, capped by `room` (a note already longer than its room may shrink,
/// not grow), and, as `<` and `>` act, never moved against the drag, so a
/// shortening drag leaves a note shorter than a snap as it is.
fn resized_length(note: &Note, delta: Tick, snap: Tick, room: Tick) -> Tick {
    let cap = room.max(note.length);
    let length = (note.length + delta).clamp(snap.min(cap), cap);
    match delta.signum() {
        -1 => length.min(note.length),
        1 => length.max(note.length),
        _ => note.length,
    }
}

impl App {
    /// What the pointer's cell is over on the Pattern screen, hit against the
    /// view the screen draws.
    fn roll_target(&self, pointer: Pointer) -> Option<Target> {
        let viewport = &self.ui.viewport;
        let geom = RollGeom::new(viewport.body, viewport.lane_rows);
        hit_roll(&geom, &self.roll_view(), pointer)
    }

    /// The grid and scroll as they are now.
    fn roll_map(&self) -> RollMap {
        let viewport = &self.ui.viewport;
        let grid = RollGeom::new(viewport.body, viewport.lane_rows).grid();
        let roll = &self.ui.roll;
        let rows = self.row_map();
        RollMap {
            grid: CellRect::new(
                grid.x,
                grid.y,
                viewport.roll_cols.min(grid.w),
                u16::from(viewport.roll_rows).min(grid.h),
            ),
            scroll_tick: roll.scroll_tick,
            ticks_per_col: roll.ticks_per_col(),
            rows,
            top: rows.top_index(roll.pitch_top, viewport.roll_rows),
            snap: roll.snap_ticks(),
        }
    }

    /// A press on the Pattern screen. A note starts a move or, on its last
    /// cell, a resize; an empty cell moves the selection when it is inside its
    /// rectangle, else starts a rectangle select.
    pub(crate) fn roll_press(
        &mut self,
        pointer: Pointer,
        button: Button,
        double: bool,
    ) -> Option<DragKind> {
        let target = self.roll_target(pointer)?;
        if self.edited_kit().is_some() {
            self.drum_press(target, button, double);
            return None;
        }
        match (button, target) {
            (Button::Left, Target::RollCell { tick, pitch }) => {
                if let Some(drag) = self.selection_drag(pointer, (tick, pitch)) {
                    return Some(DragKind::NoteMove(drag));
                }
                self.roll_leave_selection();
                self.roll_set_cursor(tick, pitch);
                if double {
                    self.keep_view(Self::roll_add_note_at_cursor);
                }
                return Some(DragKind::Rect(self.rect_drag(pointer)));
            }
            (
                Button::Left,
                Target::RollNote {
                    id, part, pitch, ..
                },
            ) => {
                return self.roll_press_note(pointer, (id, part, pitch));
            }
            (Button::Right, Target::RollNote { id, pitch, .. }) => {
                self.roll_leave_selection();
                self.roll_cursor_on_note(id, pitch);
                self.keep_view(|app| app.roll_delete_note(id));
            }
            _ => {}
        }
        None
    }

    /// Runs a press's edit with the view pinned: a press never scrolls, so
    /// the cell under the pointer stays under it (the edit's own
    /// cursor-visible scroll is skipped, as during a drag).
    pub(crate) fn keep_view(&mut self, edit: impl FnOnce(&mut Self)) {
        let pinned = std::mem::replace(&mut self.ui.view_pinned, true);
        edit(self);
        self.ui.view_pinned = pinned;
    }

    /// A left press on a note. On a note of the selection (in Visual mode)
    /// the selection stays and the drag acts on all of it; otherwise the
    /// press leaves the selection and acts on the note alone.
    fn roll_press_note(
        &mut self,
        pointer: Pointer,
        (id, part, pitch): (NoteId, NotePart, u8),
    ) -> Option<DragKind> {
        let selection = self.note_is_selected(id);
        if selection {
            self.ui.roll.lane_focus = false;
            self.freeze_selection();
        } else {
            self.roll_leave_selection();
            self.roll_cursor_on_note(id, pitch);
        }
        let drag = self.note_drag(pointer, (id, pitch), selection)?;
        Some(match part {
            NotePart::Body => DragKind::NoteMove(drag),
            NotePart::End => DragKind::NoteResize(drag),
        })
    }

    /// The move of the whole selection for a press on the empty cell `at` of
    /// its rectangle; `None` outside it or when no note is selected.
    fn selection_drag(&mut self, pointer: Pointer, at: (Tick, u8)) -> Option<NoteDrag> {
        let map = self.roll_map();
        let column = map.tick_at(pointer.col);
        let inside = self
            .selection_rect()?
            .overlaps(column..column + map.ticks_per_col, at.1);
        if self.ui.mode != Mode::Visual || !inside {
            return None;
        }
        let first = self.selected_notes().into_iter().min_by_key(|n| n.start)?;
        self.ui.roll.lane_focus = false;
        self.freeze_selection();
        let drag = self.note_drag(pointer, (first.id, at.1), true)?;
        Some(NoteDrag {
            empty_cell: Some(at),
            ..drag
        })
    }

    /// A release without a drag on an empty cell of the selection: the plain
    /// click it is elsewhere (leaves Visual, the cursor on the cell).
    pub(crate) fn selection_click(&mut self, drag: &NoteDrag) {
        if let Some((tick, pitch)) = drag.empty_cell {
            self.roll_leave_selection();
            self.roll_set_cursor(tick, pitch);
        }
    }

    /// Whether Visual mode is on and the note is part of the selection.
    fn note_is_selected(&self, id: NoteId) -> bool {
        let Some(note) = self
            .edited_pattern()
            .and_then(|p| p.notes.iter().find(|n| n.id == id))
        else {
            return false;
        };
        self.ui.mode == Mode::Visual && self.is_selected(note, self.selection_rect())
    }

    fn rect_drag(&self, pointer: Pointer) -> RectDrag {
        RectDrag {
            map: self.roll_map(),
            press_cell: (pointer.col, pointer.row),
            anchor: (self.ui.roll.cursor_tick, self.ui.roll.cursor_pitch),
        }
    }

    fn note_drag(
        &self,
        pointer: Pointer,
        (id, pitch): (NoteId, u8),
        selection: bool,
    ) -> Option<NoteDrag> {
        let pattern = self.ui.pattern?;
        let note = self.edited_pattern()?.notes.iter().find(|n| n.id == id)?;
        let map = self.roll_map();
        let roll = &self.ui.roll;
        Some(NoteDrag {
            map,
            pattern,
            grabbed: id,
            selection,
            empty_cell: None,
            press: pointer.into(),
            press_pitch: pitch,
            start0: note.start,
            length0: note.length,
            cursor0: (roll.cursor_tick, roll.cursor_pitch),
            anchor0: roll.anchor,
        })
    }

    // ---- drag updates ----------------------------------------------------

    /// The notes the drag acts on, as they were at the press.
    fn drag_originals(&self, drag: &NoteDrag) -> Vec<Note> {
        let Some(pattern) = self.drag_snapshot_pattern(drag.pattern) else {
            return Vec::new();
        };
        let selected = self.ui.roll.selected.as_ref().filter(|_| drag.selection);
        pattern
            .notes
            .iter()
            .filter(|n| match selected {
                Some(ids) => ids.contains(&n.id),
                None => n.id == drag.grabbed,
            })
            .cloned()
            .collect()
    }

    /// Writes `targets` into the pattern: only the notes that differ from
    /// what is there, so a target equal to the last one edits nothing.
    fn apply_drag_notes(&mut self, label: &str, targets: Vec<Note>) {
        let Some(pattern) = self.edited_pattern() else {
            return;
        };
        let changed: Vec<Note> = targets
            .into_iter()
            .filter(|t| {
                let now = pattern.notes.iter().find(|n| n.id == t.id);
                now.is_none_or(|n| n != t)
            })
            .collect();
        self.apply_note_edits(label, changed, None);
    }

    /// The notes follow the pointer: the grabbed note's start snaps to the
    /// grid and every note shifts by the same ticks and semitones, all or
    /// nothing (one that would leave the pattern keeps the last position).
    pub(crate) fn note_move_update(&mut self, drag: NoteDrag, pointer: Pointer) {
        let pointer_dt = drag.map.time().moved(drag.press, pointer.into());
        // Back at the press column the notes keep their exact span, even off
        // the snap grid: dragging away and back is a net no-op.
        let dt = if pointer_dt == 0 {
            0
        } else {
            snap_nearest(drag.start0 + pointer_dt, drag.map.snap) - drag.start0
        };
        let dpitch = i32::from(drag.map.pitch_at(pointer.row)) - i32::from(drag.press_pitch);
        let Some(pattern) = self.drag_snapshot_pattern(drag.pattern) else {
            return;
        };
        let targets: Option<Vec<Note>> = self
            .drag_originals(&drag)
            .iter()
            .map(|n| moved(n, dt, dpitch, pattern.length))
            .collect();
        // A target that would stack a note on one of its pitch is refused,
        // as the keys refuse it: the notes keep their last valid position.
        let Some(targets) = targets.filter(|t| !t.is_empty() && !placement_blocked(pattern, t))
        else {
            return;
        };
        self.apply_drag_notes("Move note", targets);
        self.roll_cursor_with_notes(&drag, (dt, dpitch));
    }

    /// The cursor (and the anchor of a selection) move with the notes, as
    /// after the keys' move.
    fn roll_cursor_with_notes(&mut self, drag: &NoteDrag, (dt, dpitch): (Tick, i32)) {
        let last = self.last_cursor_tick().max(0);
        let shift = |(tick, pitch): (Tick, u8)| {
            let pitch = (i32::from(pitch) + dpitch).clamp(0, 127);
            ((tick + dt).clamp(0, last), u8::try_from(pitch).unwrap_or(0))
        };
        let roll = &mut self.ui.roll;
        (roll.cursor_tick, roll.cursor_pitch) = shift(drag.cursor0);
        roll.anchor = drag.anchor0.map(shift);
    }

    /// The grabbed note's end follows the pointer, snapped and at least one
    /// snap; every selected note changes by the same length, each capped by
    /// the next note of its pitch or the pattern end (as `<` and `>` act per
    /// note).
    pub(crate) fn note_resize_update(&mut self, drag: NoteDrag, pointer: Pointer) {
        let snap = drag.map.snap;
        let pointer_dt = drag.map.time().moved(drag.press, pointer.into());
        // Back at the press column every note keeps its exact length.
        let delta = if pointer_dt == 0 {
            0
        } else {
            let raw_end = drag.start0 + drag.length0 + pointer_dt;
            (snap_nearest(raw_end, snap) - drag.start0).max(snap) - drag.length0
        };
        let Some(pattern) = self.drag_snapshot_pattern(drag.pattern) else {
            return;
        };
        let targets: Vec<Note> = self
            .drag_originals(&drag)
            .into_iter()
            .map(|n| Note {
                length: resized_length(&n, delta, snap, room_after(pattern, n.start, n.pitch)),
                ..n
            })
            .collect();
        self.apply_drag_notes("Resize note", targets);
    }

    /// The rectangle select: Visual mode with the anchor at the press cell
    /// once the pointer leaves it; the cursor follows the pointer cell.
    pub(crate) fn rect_update(&mut self, drag: RectDrag, pointer: Pointer) {
        if self.ui.mode != Mode::Visual {
            if (pointer.col, pointer.row) == drag.press_cell {
                return;
            }
            self.ui.mode = Mode::Visual;
            self.ui.roll.anchor = Some(drag.anchor);
        }
        let tick = drag.map.tick_at(pointer.col);
        self.roll_set_cursor(tick, drag.map.pitch_at(pointer.row));
    }

    /// A press acts on the grid, not on a selection or the velocity lane:
    /// leaves Visual and lane focus without scrolling (the cell was just seen
    /// on screen).
    pub(crate) fn roll_leave_selection(&mut self) {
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
    /// grid, so the note is under the cursor). A note cut at the left edge
    /// puts it on the first shown column instead: still on the note, and the
    /// press does not scroll.
    fn roll_cursor_on_note(&mut self, id: NoteId, pitch: u8) {
        let start = self
            .edited_pattern()
            .and_then(|p| p.notes.iter().find(|n| n.id == id))
            .map(|n| n.start);
        let Some(start) = start else {
            return;
        };
        self.ui.roll.cursor_tick = start.max(self.ui.roll.scroll_tick);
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
