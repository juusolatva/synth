//! The piano roll's selection (Visual mode): select, delete, move, yank and
//! paste (PLAN.md 6.5). Notes at the cursor are in `piano_roll.rs`.

use project::edit::Edit;
use project::ids::NoteId;
use project::model::Note;
use project::timing::Tick;

use crate::app::App;
use crate::coalesce::note_move_key;
use crate::keymap::Mode;
use crate::roll_math::{SelRect, moved, notes_in, placement_blocked, same_pitch_overlap};
use crate::roll_state::ClipNote;

impl App {
    /// The selection rectangle while selecting.
    pub(crate) fn selection_rect(&self) -> Option<SelRect> {
        let roll = &self.ui.roll;
        let anchor = roll.anchor?;
        Some(SelRect::new(
            anchor,
            (roll.cursor_tick, roll.cursor_pitch),
            roll.snap_ticks(),
        ))
    }

    /// The selected notes of the edited pattern (cloned).
    pub(crate) fn selected_notes(&self) -> Vec<Note> {
        let (Some(rect), Some(pattern)) = (self.selection_rect(), self.edited_pattern()) else {
            return Vec::new();
        };
        match &self.ui.roll.selected {
            Some(ids) => pattern
                .notes
                .iter()
                .filter(|n| ids.contains(&n.id))
                .cloned()
                .collect(),
            None => {
                // Notes without a row (outside the drum kit) stay out.
                let map = self.row_map();
                notes_in(pattern, rect)
                    .filter(|n| map.holds(n))
                    .cloned()
                    .collect()
            }
        }
    }

    /// Whether `note` is part of the selection `rect` (the frozen set once an
    /// edit has started).
    pub(crate) fn is_selected(&self, note: &Note, rect: Option<SelRect>) -> bool {
        match &self.ui.roll.selected {
            Some(ids) => ids.contains(&note.id),
            None => rect.is_some_and(|r| r.contains(note) && self.row_map().holds(note)),
        }
    }

    /// Fixes the selection to the notes in the rectangle now, so moving the
    /// rectangle with them (`note_move`) never adds notes it passes over.
    pub(crate) fn freeze_selection(&mut self) {
        if self.ui.roll.selected.is_none() {
            let ids = self.selected_notes().iter().map(|n| n.id).collect();
            self.ui.roll.selected = Some(ids);
        }
    }

    pub(crate) fn select_toggle(&mut self) {
        if self.ui.mode == Mode::Visual {
            self.leave_visual();
        } else if self.ui.pattern.is_some() {
            self.ui.mode = Mode::Visual;
            let roll = &mut self.ui.roll;
            roll.anchor = Some((roll.cursor_tick, roll.cursor_pitch));
        }
    }

    pub(crate) fn select_delete(&mut self) {
        let Some(pattern) = self.ui.pattern else {
            return;
        };
        let edits: Vec<Edit> = self
            .selected_notes()
            .iter()
            .map(|n| Edit::RemoveNote { pattern, id: n.id })
            .collect();
        self.leave_visual();
        if edits.is_empty() {
            self.set_status("No notes selected");
            return;
        }
        let count = edits.len();
        if self.edit("Delete notes", Edit::Group(edits), None) {
            self.set_status(format!("Deleted {count} notes"));
        }
    }

    /// Copies the selection, relative to its top-left corner, and returns to
    /// Normal mode.
    pub(crate) fn yank(&mut self) {
        let (Some(rect), notes) = (self.selection_rect(), self.selected_notes()) else {
            return;
        };
        self.leave_visual();
        if notes.is_empty() {
            self.set_status("No notes selected");
            return;
        }
        self.ui.roll.clipboard = notes
            .iter()
            .map(|n| ClipNote {
                dt_ticks: n.start - rect.tick_lo,
                dpitch: i16::from(n.pitch) - i16::from(rect.pitch_hi),
                length_ticks: n.length,
                velocity: n.velocity,
                pitch: n.pitch,
            })
            .collect();
        self.set_status(format!("Yanked {} notes", notes.len()));
    }

    /// Pastes the clipboard with its top-left corner at the cursor; in the drum
    /// grid each hit stays on its pad and only the cursor's step counts. Notes
    /// whose pitch leaves 0..=127 or has no pad, whose start leaves the pattern or that would
    /// overlap a note of the same pitch are dropped.
    pub(crate) fn paste(&mut self) {
        let (Some(pattern), Some(length)) =
            (self.ui.pattern, self.edited_pattern().map(|p| p.length))
        else {
            return;
        };
        if self.ui.roll.clipboard.is_empty() {
            self.set_status("Nothing to paste");
            return;
        }
        let clip = self.ui.roll.clipboard.clone();
        let mut edits = Vec::new();
        let mut placed: Vec<Note> = Vec::new();
        for cn in &clip {
            let Some(note) = self.pasted_note(cn, length, &placed) else {
                continue;
            };
            placed.push(note.clone());
            edits.push(Edit::AddNote { pattern, note });
        }
        let (pasted, dropped) = (edits.len(), clip.len() - edits.len());
        if pasted == 0 || self.edit("Paste", Edit::Group(edits), None) {
            self.set_status(format!("Pasted {pasted}, dropped {dropped}"));
        }
    }

    /// The note `cn` makes when pasted at the cursor, unless it leaves the
    /// pitch range or the pattern (`length`) or overlaps a note of its pitch
    /// in the pattern or in `placed`.
    fn pasted_note(&mut self, cn: &ClipNote, length: Tick, placed: &[Note]) -> Option<Note> {
        let roll = &self.ui.roll;
        let start: Tick = roll.cursor_tick + cn.dt_ticks;
        let drums = self.edited_kit().is_some();
        let pitch = if drums {
            cn.pitch
        } else {
            u8::try_from(i16::from(roll.cursor_pitch) + cn.dpitch)
                .ok()
                .filter(|p| *p <= 127)?
        };
        if !(0..length).contains(&start) {
            return None;
        }
        let note = Note {
            id: NoteId(self.project.alloc_session_id()),
            start,
            length: cn.length_ticks,
            pitch,
            velocity: cn.velocity,
        };
        // A hit whose pad the kit does not have is dropped.
        if drums && !self.row_map().holds(&note) {
            return None;
        }
        let existing = self.edited_pattern().map_or(&[][..], |p| &p.notes[..]);
        // Notes at or past the pattern end are silent and block nothing.
        let taken = existing
            .iter()
            .filter(|n| n.start < length)
            .chain(placed)
            .any(|n| same_pitch_overlap(n, &note));
        (!taken).then_some(note)
    }

    /// Moves the note under the cursor or the selection by `dt` ticks and
    /// `dpitch` rows, and the cursor (and anchor) with it, so the next
    /// press moves the same notes. All or nothing: one note that would leave
    /// the pattern or the pitch range, or land on a note of its pitch that
    /// stays, blocks the move.
    pub(crate) fn note_move(&mut self, dt: Tick, dpitch: i32) {
        let targets = self.edit_targets();
        if targets.is_empty() {
            self.set_error("No note here");
            return;
        }
        let length = self.edited_pattern().map_or(0, |p| p.length);
        let map = self.row_map();
        let moved_notes: Option<Vec<Note>> = targets
            .iter()
            .map(|n| {
                let pitch = map.offset(n.pitch, dpitch)?;
                moved(n, dt, i32::from(pitch) - i32::from(n.pitch), length)
            })
            .collect();
        let blocked = |notes: &[Note]| {
            self.edited_pattern()
                .is_some_and(|p| placement_blocked(p, notes))
        };
        let Some(notes) = moved_notes.filter(|notes| !blocked(notes)) else {
            self.set_error("Note blocked");
            return;
        };
        let key = notes.iter().map(|n| n.id).min().map(note_move_key);
        if self.apply_note_edits("Move note", notes, key) {
            self.shift_cursor_with_notes(dt, dpitch);
        }
    }

    fn shift_cursor_with_notes(&mut self, dt: Tick, dpitch: i32) {
        let last = self.last_cursor_tick().max(0);
        let map = self.row_map();
        let shift =
            |(tick, pitch): (Tick, u8)| ((tick + dt).clamp(0, last), map.step(pitch, dpitch));
        let roll = &mut self.ui.roll;
        (roll.cursor_tick, roll.cursor_pitch) = shift((roll.cursor_tick, roll.cursor_pitch));
        roll.anchor = roll.anchor.map(shift);
        self.ensure_cursor_visible();
    }
}
