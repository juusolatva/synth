//! The piano roll: cursor, snap, zoom, follow and note edits at the cursor
//! (PLAN.md 6.4, 6.5). Selection edits live in `roll_select.rs`.

use project::edit::Edit;
use project::ids::{NoteId, PatternId};
use project::model::{MAX_PADS, Note};
use project::timing::{Tick, snap_floor};

use crate::action::Action;
use crate::app::{AUDITION_MS, App, AuditionReq};
use crate::coalesce::{note_len_key, velocity_key};
use crate::drum_roll::hit_in_step;
use crate::grid::{DEFAULT_PITCH, NEW_NOTE_VELOCITY, VELOCITY_STEP, highest_pitch};
use crate::keymap::Mode;
use crate::roll_math::{
    Window, ensure_visible, note_under, page_scroll, room_after, visible_range,
};
use crate::view::Screen;

impl App {
    /// Carries out the Pattern screen's actions.
    pub(crate) fn dispatch_pattern(&mut self, action: Action) {
        // `K`/`J` pick the pad on a drum track's Instrument screen.
        let pads = self.ui.screen == Screen::Instrument && self.edited_kit().is_some();
        match action {
            Action::CursorOctaveUp if pads => return self.select_pad(true),
            Action::CursorOctaveDown if pads => return self.select_pad(false),
            _ => {}
        }
        let snap = self.ui.roll.snap_ticks();
        // `K`/`J` jump an octave, or to the top and bottom pad.
        let jump = if self.edited_kit().is_some() {
            MAX_PADS as i32
        } else {
            12
        };
        match action {
            Action::CursorLeft => self.move_cursor(-snap, 0),
            Action::CursorRight => self.move_cursor(snap, 0),
            Action::CursorUp => self.move_cursor(0, 1),
            Action::CursorDown => self.move_cursor(0, -1),
            Action::CursorPageLeft => self.move_cursor(-self.bar_ticks(), 0),
            Action::CursorPageRight => self.move_cursor(self.bar_ticks(), 0),
            Action::CursorOctaveUp => self.move_cursor(0, jump),
            Action::CursorOctaveDown => self.move_cursor(0, -jump),
            Action::NoteToggle => self.note_toggle(),
            Action::StepDelete => self.note_delete(),
            Action::StepVelocityUp | Action::LaneVelUp => {
                self.note_velocity(i16::from(VELOCITY_STEP));
            }
            Action::StepVelocityDown | Action::LaneVelDown => {
                self.note_velocity(-i16::from(VELOCITY_STEP));
            }
            Action::LaneFocusToggle => self.lane_focus_toggle(),
            Action::LaneExit => self.lane_exit(),
            Action::LanePrevNote => self.lane_step(false),
            Action::LaneNextNote => self.lane_step(true),
            Action::RollSnapNext => self.change_snap(true),
            Action::RollSnapPrev => self.change_snap(false),
            Action::RollZoomIn => self.change_zoom(true),
            Action::RollZoomOut => self.change_zoom(false),
            Action::NoteLonger => self.length_key(true),
            Action::NoteShorter => self.length_key(false),
            Action::NoteMoveLeft => self.note_move(-snap, 0),
            Action::NoteMoveRight => self.note_move(snap, 0),
            Action::NoteMoveUp => self.note_move(0, 1),
            Action::NoteMoveDown => self.note_move(0, -1),
            Action::SelectToggle => self.select_toggle(),
            Action::SelectCancel => self.leave_visual(),
            Action::SelectDelete => self.select_delete(),
            Action::Yank => self.yank(),
            Action::Paste => self.paste(),
            Action::InsertStart => self.start_insert(),
            Action::PatternQuantize => self.quantize(),
            _ => {}
        }
    }

    // ---- cursor ----------------------------------------------------------

    /// The last tick the cursor can stand on: the start of the pattern's last
    /// snap cell.
    pub(crate) fn last_cursor_tick(&self) -> Tick {
        let snap = self.ui.roll.snap_ticks();
        let length = self.edited_pattern().map_or(1, |p| p.length.max(1));
        (length + snap - 1) / snap * snap - snap
    }

    /// The highest tick the cursor may keep after an edit: the last snap
    /// boundary, or while the lane has focus the last tick of the pattern, so
    /// the cursor stays on an off-grid note start.
    pub(crate) fn cursor_clamp_max(&self) -> Tick {
        let last = self.last_cursor_tick().max(0);
        if !self.ui.roll.lane_focus {
            return last;
        }
        let length = self.edited_pattern().map_or(1, |p| p.length.max(1));
        last.max(length - 1)
    }

    /// The roll's horizontal extent as the frontend reported it.
    pub(crate) fn roll_window(&self) -> Window {
        Window {
            cols: self.ui.viewport.roll_cols.max(1),
            ticks_per_col: self.ui.roll.ticks_per_col(),
        }
    }

    /// Scrolls the least that keeps the cursor inside the window.
    pub(crate) fn ensure_cursor_visible(&mut self) {
        if self.scroll_frozen() {
            return;
        }
        let roll = &self.ui.roll;
        // The cursor cell is as wide as the snap, and at least one column of
        // context stays between the cursor and the window edge.
        let margin = u16::try_from((roll.snap_ticks() / roll.ticks_per_col()).max(1)).unwrap_or(1);
        self.ui.roll.scroll_tick = ensure_visible(
            roll.scroll_tick,
            roll.cursor_tick,
            self.roll_window(),
            margin,
        );
        let map = self.row_map();
        self.ui.ensure_pitch_visible(&map);
    }

    /// Puts the cursor on tick 0 at the default pitch (the highest note of a
    /// pattern that has notes) and scrolls to it.
    pub(crate) fn reset_cursor(&mut self) {
        self.ui.roll.cursor_tick = 0;
        self.ui.roll.scroll_tick = 0;
        self.ui.roll.cursor_pitch = self
            .edited_pattern()
            .and_then(highest_pitch)
            .unwrap_or(DEFAULT_PITCH);
        self.ui.roll.synth_pitch = None;
        let map = self.row_map();
        self.ui.center_pitch(&map);
        self.snap_cursor_to_pad();
    }

    /// Moves the cursor by time and by rows. A horizontal step lands on the snap grid (floored),
    /// also after the lane put the cursor on an off-grid note or a bar is not
    /// a whole number of snaps.
    pub(crate) fn move_cursor(&mut self, dt_ticks: Tick, rows: i32) {
        let last = self.last_cursor_tick().max(0);
        let mut tick = self.ui.roll.cursor_tick + dt_ticks;
        if dt_ticks != 0 {
            tick = snap_floor(tick, self.ui.roll.snap_ticks());
        }
        self.ui.roll.cursor_tick = tick.clamp(0, last);
        self.ui.roll.selected = None;
        self.ui.roll.cursor_pitch = self.row_map().step(self.ui.roll.cursor_pitch, rows);
        self.ensure_cursor_visible();
    }

    // ---- snap, zoom, follow ----------------------------------------------

    fn change_snap(&mut self, finer: bool) {
        self.ui.roll.step_snap(finer);
        self.set_status(format!(
            "Snap {}",
            crate::snap::SNAPS[self.ui.roll.snap_index].label
        ));
        self.ensure_cursor_visible();
    }

    fn change_zoom(&mut self, zoom_in: bool) {
        self.ui.roll.step_zoom(zoom_in);
        self.set_status(format!("Zoom {} ticks/col", self.ui.roll.ticks_per_col()));
        self.ensure_cursor_visible();
    }

    pub(crate) fn follow_toggle(&mut self) {
        self.ui.follow = !self.ui.follow;
        self.set_status(if self.ui.follow {
            "Follow on"
        } else {
            "Follow off"
        });
    }

    /// The playhead in pattern ticks, while it is inside a clip of the edited
    /// pattern on the edited track.
    pub(crate) fn roll_playhead_tick(&self) -> Option<Tick> {
        let pattern = self.edited_pattern()?;
        let at = self.playhead_tick();
        let clip = self
            .edited_track()?
            .clips
            .iter()
            .find(|c| c.pattern == pattern.id && (c.start..c.start + c.length).contains(&at))?;
        Some((at - clip.start + clip.offset).rem_euclid(pattern.length.max(1)))
    }

    /// Page-flips the view of the current screen to the playhead while
    /// following (once per frame).
    pub(crate) fn follow_playhead(&mut self) {
        if self.scroll_frozen() {
            return;
        }
        if !(self.ui.follow && self.playing) {
            return;
        }
        match self.ui.screen {
            Screen::Pattern => self.follow_roll(),
            Screen::Arrangement => self.follow_arrangement(),
            _ => {}
        }
    }

    fn follow_roll(&mut self) {
        let Some(tick) = self.roll_playhead_tick() else {
            return;
        };
        let window = self.roll_window();
        if !visible_range(self.ui.roll.scroll_tick, window).contains(&tick) {
            self.ui.roll.scroll_tick = page_scroll(tick, window);
        }
    }

    // ---- notes at the cursor ---------------------------------------------

    /// The note under the roll's cursor. In the drum grid it is the hit in
    /// the cursor's step, except while the velocity lane has the cursor on a
    /// note's exact start.
    pub(crate) fn note_under_cursor(&self) -> Option<&Note> {
        let roll = &self.ui.roll;
        let pattern = self.edited_pattern()?;
        let (tick, pitch) = (roll.cursor_tick, roll.cursor_pitch);
        if self.edited_kit().is_some() && !roll.lane_focus {
            return hit_in_step(pattern, pitch, tick, roll.snap_ticks());
        }
        note_under(pattern, tick, pitch)
    }

    fn note_toggle(&mut self) {
        let Some(pattern) = self.ui.pattern else {
            self.set_error("No pattern to edit");
            return;
        };
        if self.edited_kit().is_some() {
            return self.drum_toggle(pattern);
        }
        if let Some(id) = self.note_under_cursor().map(|n| n.id) {
            self.edit("Remove note", Edit::RemoveNote { pattern, id }, None);
            return;
        }
        self.note_add(pattern);
    }

    /// Adds a note of one snap at the cursor (`Enter` on an empty cell, and
    /// the double click).
    pub(crate) fn note_add(&mut self, pattern: PatternId) {
        let (start, pitch) = (self.ui.roll.cursor_tick, self.ui.roll.cursor_pitch);
        let Some(length) = self.new_note_length() else {
            self.set_error("Note blocked");
            return;
        };
        let note = Note {
            id: NoteId(self.project.alloc_session_id()),
            start,
            length,
            pitch,
            velocity: NEW_NOTE_VELOCITY,
        };
        if self.edit("Add note", Edit::AddNote { pattern, note }, None) {
            self.audition_new_note(pitch);
        }
    }

    /// Sounds a note that was just added.
    pub(crate) fn audition_new_note(&mut self, pitch: u8) {
        self.audition(AuditionReq {
            pitch,
            vel: NEW_NOTE_VELOCITY,
            gate_ms: AUDITION_MS as u32,
            retrigger: true,
            live: false,
        });
    }

    /// The length of a note added at the cursor: one snap, or what fits
    /// before the pattern end (and the next note of the pitch). `None` when
    /// the next note leaves less than that.
    fn new_note_length(&self) -> Option<Tick> {
        let roll = &self.ui.roll;
        let pattern = self.edited_pattern()?;
        let want = roll.snap_ticks().min(pattern.length - roll.cursor_tick);
        let room = room_after(pattern, roll.cursor_tick, roll.cursor_pitch);
        (want > 0 && room >= want).then_some(want)
    }

    pub(crate) fn note_delete(&mut self) {
        let Some(pattern) = self.ui.pattern else {
            return;
        };
        match self.note_under_cursor().map(|n| n.id) {
            Some(id) => {
                self.edit("Delete note", Edit::RemoveNote { pattern, id }, None);
            }
            None => self.set_error("No note here"),
        }
    }

    fn note_velocity(&mut self, delta: i16) {
        let targets = self.edit_targets();
        if targets.is_empty() {
            self.set_error("No note here");
            return;
        }
        let key = targets.iter().map(|n| n.id).min().map(velocity_key);
        let changed: Vec<Note> = targets
            .into_iter()
            .filter_map(|note| {
                let velocity = (i16::from(note.velocity) + delta).clamp(1, 127);
                let velocity = u8::try_from(velocity).ok()?;
                (velocity != note.velocity).then_some(Note { velocity, ..note })
            })
            .collect();
        self.apply_note_edits("Note velocity", changed, key);
    }

    /// `<` and `>`, which the drum grid has no use for.
    fn length_key(&mut self, longer: bool) {
        if self.edited_kit().is_some() {
            self.set_status("Drum hits have no length");
        } else {
            self.note_length(longer);
        }
    }

    /// Lengthens or shortens the note under the cursor or the selected notes
    /// by one snap: at most to the next note of the pitch or the pattern end,
    /// at least one snap.
    fn note_length(&mut self, longer: bool) {
        let snap = self.ui.roll.snap_ticks();
        let targets = self.edit_targets();
        if targets.is_empty() {
            self.set_error("No note here");
            return;
        }
        let Some(pattern) = self.edited_pattern() else {
            return;
        };
        let key = targets.iter().map(|n| n.id).min().map(note_len_key);
        let changed: Vec<Note> = targets
            .into_iter()
            .filter_map(|note| {
                let length = if longer {
                    (note.length + snap).min(room_after(pattern, note.start, note.pitch))
                } else {
                    (note.length - snap).max(snap)
                };
                let grew = longer && length > note.length;
                let shrank = !longer && length < note.length;
                (grew || shrank).then_some(Note { length, ..note })
            })
            .collect();
        if !self.apply_note_edits("Note length", changed, key) {
            self.set_error("Note blocked");
        }
    }

    /// The notes a note edit acts on: the selection while selecting, else the
    /// note under the cursor.
    pub(crate) fn edit_targets(&mut self) -> Vec<Note> {
        if self.ui.roll.anchor.is_some() {
            self.freeze_selection();
            return self.selected_notes();
        }
        self.note_under_cursor().cloned().into_iter().collect()
    }

    /// Replaces `notes` in the edited pattern: one `SetNote`, or one group for
    /// several, with `key` (taken from the lowest id of all the targets, not
    /// only the changed notes, so a held key stays one undo step). Returns
    /// whether an edit was applied.
    pub(crate) fn apply_note_edits(
        &mut self,
        label: &str,
        notes: Vec<Note>,
        key: Option<u64>,
    ) -> bool {
        let Some(pattern) = self.ui.pattern.filter(|_| !notes.is_empty()) else {
            return false;
        };
        let mut edits: Vec<Edit> = notes
            .into_iter()
            .map(|note| Edit::SetNote { pattern, note })
            .collect();
        let edit = if edits.len() == 1 {
            edits.remove(0)
        } else {
            Edit::Group(edits)
        };
        self.edit(label, edit, key)
    }

    // ---- velocity lane ---------------------------------------------------

    /// The `(start, pitch)` of the note start before (`forward` false) or
    /// after the cursor, in pattern order: by start, then pitch. Notes at or
    /// past the pattern end are not counted.
    fn neighbour_note(&self, forward: bool) -> Option<(Tick, u8)> {
        let pattern = self.edited_pattern()?;
        let here = (self.ui.roll.cursor_tick, self.ui.roll.cursor_pitch);
        let map = self.row_map();
        let mut keys: Vec<(Tick, u8)> = pattern
            .notes
            .iter()
            .filter(|n| n.start < pattern.length && map.holds(n))
            .map(|n| (n.start, n.pitch))
            .collect();
        keys.sort_unstable();
        if forward {
            keys.into_iter().find(|key| *key > here)
        } else {
            keys.into_iter().rev().find(|key| *key < here)
        }
    }

    /// Puts the cursor on a note start (exactly, even off the snap grid, so
    /// the note is under the cursor).
    fn jump_to_note(&mut self, (tick, pitch): (Tick, u8)) {
        self.ui.roll.cursor_tick = tick;
        self.ui.roll.cursor_pitch = pitch;
        self.ensure_cursor_visible();
    }

    /// Gives the keys back to the grid and puts the cursor back on it.
    fn lane_exit(&mut self) {
        let roll = &mut self.ui.roll;
        roll.lane_focus = false;
        roll.cursor_tick = snap_floor(roll.cursor_tick, roll.snap_ticks());
        self.ensure_cursor_visible();
    }

    fn lane_step(&mut self, forward: bool) {
        match self.neighbour_note(forward) {
            Some(key) => self.jump_to_note(key),
            None => self.set_status("No more notes"),
        }
    }

    /// Gives the lane the keys and, when no note is under the cursor, moves
    /// to the next note (else the last one) so velocity edits have a target.
    fn lane_focus_toggle(&mut self) {
        if self.ui.roll.lane_focus {
            self.lane_exit();
            return;
        }
        if self.ui.pattern.is_none() {
            self.set_error("No pattern to edit");
            return;
        }
        // The hit of the cursor's step may start later than the cursor.
        let hit = self
            .edited_kit()
            .and_then(|_| self.note_under_cursor())
            .map(|n| (n.start, n.pitch));
        self.ui.roll.lane_focus = true;
        if let Some(key) = hit {
            self.jump_to_note(key);
        } else if self.note_under_cursor().is_none() {
            let target = self
                .neighbour_note(true)
                .or_else(|| self.neighbour_note(false));
            match target {
                Some(key) => self.jump_to_note(key),
                None => self.set_status("No notes in the pattern"),
            }
        }
    }

    /// The mode a key press is read in after `Esc`, a screen change or
    /// anything else that drops the selection.
    pub(crate) fn leave_visual(&mut self) {
        if self.ui.mode == Mode::Visual {
            self.ui.mode = Mode::Normal;
        }
        if self.ui.roll.lane_focus {
            self.lane_exit();
        }
        self.ui.roll.anchor = None;
        self.ui.roll.selected = None;
    }
}
