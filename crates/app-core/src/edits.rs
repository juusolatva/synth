//! Editing: turning user intents into project edits, and edits into engine
//! commands (PLAN.md 2.4, 4.4).

use std::path::PathBuf;

use engine::Command;
use project::dirty::Dirty;
use project::edit::Edit;
use project::ids::{NoteId, PatternId, Slot, TrackId};
use project::model::{InstrumentRef, LoopRegion, Note, Pattern, TempoPoint, Track};
use project::patch::PatchSpec;
use project::patch_param::rows_for;
use project::timing::{Tick, bar_len_ticks, bar_ticks};
use project::validate::{clamp_bpm, find_pattern};

use crate::app::{AUDITION_MS, App, Audition, AuditionReq, GATE_RANGE_MS};
use crate::coalesce::velocity_key;
use crate::command_line::{self, CommandLine};
use crate::grid::{DEFAULT_PITCH, NEW_NOTE_VELOCITY, highest_pitch};
use crate::keymap::Mode;
use crate::roll_math::{Window, ensure_visible, note_under};
use crate::song::INIT_PATCH_NAME;
use crate::ui_model::Picker;

impl App {
    // ---- queries over the project ----------------------------------------

    pub(crate) fn slot0_track(&self) -> Option<&Track> {
        self.project.tracks.iter().find(|t| t.slot == Slot(0))
    }

    /// The edited track: `ui.track` while it exists, else the lowest slot
    /// among the tracks with a clip of the edited pattern, else the track
    /// with the lowest slot. Audition and the patch picker work on this track.
    pub(crate) fn edited_track(&self) -> Option<&Track> {
        let explicit = self
            .ui
            .track
            .and_then(|id| self.project.tracks.iter().find(|t| t.id == id));
        explicit.or_else(|| self.derived_track(self.ui.pattern))
    }

    /// The lowest-slot track with a clip of `pattern`, else the lowest slot.
    fn derived_track(&self, pattern: Option<PatternId>) -> Option<&Track> {
        let by_slot = |t: &&Track| t.slot;
        let owner = self
            .project
            .tracks
            .iter()
            .filter(|t| pattern.is_some_and(|id| t.clips.iter().any(|c| c.pattern == id)))
            .min_by_key(by_slot);
        owner.or_else(|| self.project.tracks.iter().min_by_key(by_slot))
    }

    /// The patch of the edited track.
    pub(crate) fn edited_patch_spec(&self) -> Option<&PatchSpec> {
        let InstrumentRef::Synth(id) = self.edited_track()?.instrument;
        self.project.patches.iter().find(|p| p.id == id)
    }

    /// The pattern of the first clip of the slot-0 track, else the first pattern.
    pub(crate) fn default_pattern(&self) -> Option<PatternId> {
        self.slot0_track()
            .and_then(|t| t.clips.first())
            .map(|c| c.pattern)
            .filter(|id| find_pattern(&self.project, *id).is_some())
            .or_else(|| self.project.patterns.first().map(|p| p.id))
    }

    pub(crate) fn edited_pattern(&self) -> Option<&Pattern> {
        find_pattern(&self.project, self.ui.pattern?)
    }

    /// The first clip (slot-0 track first) that plays the edited pattern.
    pub(crate) fn clip_of_edited_pattern(&self) -> Option<&project::model::Clip> {
        let id = self.ui.pattern?;
        let slot0 = self.slot0_track().into_iter();
        let others = self.project.tracks.iter().filter(|t| t.slot != Slot(0));
        slot0
            .chain(others)
            .flat_map(|t| t.clips.iter())
            .find(|c| c.pattern == id)
    }

    /// The last tick the cursor can stand on: the start of the pattern's last
    /// snap cell.
    fn last_cursor_tick(&self) -> Tick {
        let snap = self.ui.roll.snap_ticks();
        let length = self.edited_pattern().map_or(1, |p| p.length.max(1));
        (length + snap - 1) / snap * snap - snap
    }

    /// The song tick the cursor plays at: inside the first clip of the pattern.
    pub(crate) fn cursor_song_tick(&self) -> Tick {
        let at = self.ui.roll.cursor_tick;
        match (self.clip_of_edited_pattern(), self.edited_pattern()) {
            (Some(clip), Some(pat)) => {
                clip.start + (at - clip.offset).rem_euclid(pat.length.max(1))
            }
            _ => at,
        }
    }

    /// The roll's horizontal extent as the frontend reported it.
    fn roll_window(&self) -> Window {
        Window {
            cols: self.ui.viewport.roll_cols.max(1),
            ticks_per_col: self.ui.roll.ticks_per_col(),
        }
    }

    /// Scrolls the least that keeps the cursor inside the window.
    pub(crate) fn ensure_cursor_visible(&mut self) {
        let roll = &self.ui.roll;
        // The cursor cell is as wide as the snap.
        let margin = u16::try_from(roll.snap_ticks() / roll.ticks_per_col()).unwrap_or(1);
        self.ui.roll.scroll_tick = ensure_visible(
            roll.scroll_tick,
            roll.cursor_tick,
            self.roll_window(),
            margin,
        );
        self.ui.ensure_pitch_visible();
    }

    /// Length of a bar in ticks.
    pub(crate) fn bar_ticks(&self) -> Tick {
        bar_len_ticks(self.project.timing.time_signature)
    }

    // ---- cursor ----------------------------------------------------------

    /// Puts the cursor on tick 0 at the default pitch (the highest note of a
    /// pattern that has notes) and scrolls to it.
    pub(crate) fn reset_cursor(&mut self) {
        self.ui.roll.cursor_tick = 0;
        self.ui.roll.scroll_tick = 0;
        self.ui.roll.cursor_pitch = self
            .edited_pattern()
            .and_then(highest_pitch)
            .unwrap_or(DEFAULT_PITCH);
        self.ui.center_pitch();
    }

    pub(crate) fn move_cursor(&mut self, dt_ticks: Tick, semitones: i32) {
        let last = self.last_cursor_tick().max(0);
        self.ui.roll.cursor_tick = (self.ui.roll.cursor_tick + dt_ticks).clamp(0, last);
        let pitch = (i32::from(self.ui.roll.cursor_pitch) + semitones).clamp(0, 127);
        self.ui.roll.cursor_pitch = u8::try_from(pitch).unwrap_or(DEFAULT_PITCH);
        self.ensure_cursor_visible();
    }

    /// After the project changed under the UI (undo, redo): keeps the edited
    /// pattern and the cursor valid.
    pub(crate) fn revalidate_ui(&mut self) {
        let valid = self
            .ui
            .pattern
            .is_some_and(|id| find_pattern(&self.project, id).is_some());
        if !valid {
            self.ui.pattern = self.default_pattern();
        }
        let stale_track = self
            .ui
            .track
            .is_some_and(|id| !self.project.tracks.iter().any(|t| t.id == id));
        if stale_track {
            self.ui.track = None;
        }
        self.ui.roll.cursor_tick = self
            .ui
            .roll
            .cursor_tick
            .clamp(0, self.last_cursor_tick().max(0));
        self.ensure_cursor_visible();
        let rows = self.edited_patch_spec().map_or(0, |p| rows_for(p).count());
        self.ui.instrument.row = self.ui.instrument.row.min(rows.saturating_sub(1));
    }

    pub(crate) fn cycle_pattern(&mut self, dir: isize) {
        let ids: Vec<PatternId> = self.project.patterns.iter().map(|p| p.id).collect();
        if ids.is_empty() {
            return;
        }
        let at = self
            .ui
            .pattern
            .and_then(|id| ids.iter().position(|i| *i == id))
            .unwrap_or(0);
        let next = (at as isize + dir).rem_euclid(ids.len() as isize) as usize;
        self.ui.pattern = Some(ids[next]);
        self.ui.track = self.rederived_track();
        self.revalidate_ui();
        let name = self.edited_pattern().map(|p| p.name.clone());
        if let Some(name) = name {
            self.set_status(format!("Pattern: {name}"));
        }
    }

    /// The explicit track after the edited pattern changed: the current track
    /// if it has a clip of the pattern, else the lowest-slot track that has
    /// one, else none (the derived rule then picks the lowest slot).
    fn rederived_track(&self) -> Option<TrackId> {
        let pattern = self.ui.pattern?;
        let plays = |t: &Track| t.clips.iter().any(|c| c.pattern == pattern);
        let current = self.edited_track().filter(|t| plays(t));
        let owner = || self.derived_track(Some(pattern)).filter(|t| plays(t));
        current.or_else(owner).map(|t| t.id)
    }

    // ---- applying edits --------------------------------------------------

    /// Applies `edit` through the undo history and tells the engine. A failed
    /// edit leaves the project unchanged and shows the error in the status
    /// line. Returns whether it was applied.
    pub fn edit(&mut self, label: &str, edit: Edit, coalesce: Option<u64>) -> bool {
        match self
            .project
            .edit(&mut self.history, label, edit, coalesce, self.now_ms)
        {
            Ok(dirty) => {
                self.project_changed(&dirty);
                true
            }
            Err(e) => {
                self.set_status(format!("{label}: {e}"));
                false
            }
        }
    }

    pub(crate) fn undo(&mut self) {
        let label = self.history.undo_label().map(str::to_owned);
        match self.history.undo(&mut self.project) {
            None => self.set_status("Nothing to undo"),
            Some(Ok(dirty)) => {
                self.project_changed(&dirty);
                self.set_status(format!("Undo: {}", label.unwrap_or_default()));
            }
            Some(Err(e)) => self.set_status(format!("Undo failed: {e}")),
        }
    }

    pub(crate) fn redo(&mut self) {
        let label = self.history.redo_label().map(str::to_owned);
        match self.history.redo(&mut self.project) {
            None => self.set_status("Nothing to redo"),
            Some(Ok(dirty)) => {
                self.project_changed(&dirty);
                self.set_status(format!("Redo: {}", label.unwrap_or_default()));
            }
            Some(Err(e)) => self.set_status(format!("Redo failed: {e}")),
        }
    }

    fn project_changed(&mut self, dirty: &Dirty) {
        self.dirty = true;
        self.revalidate_ui();
        self.translate(dirty);
    }

    // ---- step grid -------------------------------------------------------

    /// The note under the roll's cursor.
    fn note_under_cursor(&self) -> Option<&Note> {
        let roll = &self.ui.roll;
        let pattern = self.edited_pattern()?;
        note_under(pattern, roll.cursor_tick, roll.cursor_pitch)
    }

    pub(crate) fn step_toggle(&mut self) {
        let Some(pattern) = self.ui.pattern else {
            self.set_status("No pattern to edit");
            return;
        };
        let (start, pitch) = (self.ui.roll.cursor_tick, self.ui.roll.cursor_pitch);
        let existing = self.note_under_cursor().map(|n| n.id);
        if let Some(id) = existing {
            self.edit("Remove note", Edit::RemoveNote { pattern, id }, None);
            return;
        }
        let note = Note {
            id: NoteId(self.project.alloc_session_id()),
            start,
            length: self.ui.roll.snap_ticks(),
            pitch,
            velocity: NEW_NOTE_VELOCITY,
        };
        let vel = note.velocity;
        if self.edit("Add note", Edit::AddNote { pattern, note }, None) {
            self.audition(AuditionReq {
                pitch,
                vel,
                gate_ms: AUDITION_MS as u32,
                retrigger: true,
            });
        }
    }

    /// Sounds a note for its gate, if the transport is stopped and audio
    /// runs. Returns whether the note sounds.
    pub(crate) fn audition(&mut self, req: AuditionReq) -> bool {
        if self.playing || self.engine_rate().is_none() {
            return false;
        }
        let Some(track) = self.edited_track().map(|t| t.slot.0) else {
            return false;
        };
        let (pitch, vel) = (req.pitch, req.vel);
        let off_at_ms = self.now_ms + u64::from(req.gate_ms);
        let sounding = self
            .auditions
            .iter_mut()
            .find(|a| a.pitch == pitch && a.track == track);
        match sounding {
            Some(a) => {
                a.off_at_ms = off_at_ms;
                if req.retrigger {
                    self.outbox.push(Command::NoteOn { track, pitch, vel });
                }
            }
            None => {
                self.outbox.push(Command::NoteOn { track, pitch, vel });
                self.auditions.push(Audition {
                    pitch,
                    track,
                    off_at_ms,
                });
            }
        }
        true
    }

    pub(crate) fn step_delete(&mut self) {
        let Some(pattern) = self.ui.pattern else {
            return;
        };
        match self.note_under_cursor().map(|n| n.id) {
            Some(id) => {
                self.edit("Delete note", Edit::RemoveNote { pattern, id }, None);
            }
            None => self.set_status("No note here"),
        }
    }

    pub(crate) fn step_velocity(&mut self, delta: i16) {
        let Some(pattern) = self.ui.pattern else {
            return;
        };
        let Some(mut note) = self.note_under_cursor().cloned() else {
            self.set_status("No note here");
            return;
        };
        let velocity = (i16::from(note.velocity) + delta).clamp(1, 127);
        let velocity = u8::try_from(velocity).unwrap_or(note.velocity);
        if velocity == note.velocity {
            return;
        }
        note.velocity = velocity;
        let key = velocity_key(note.id);
        self.edit("Note velocity", Edit::SetNote { pattern, note }, Some(key));
    }

    pub(crate) fn toggle_loop(&mut self) {
        let region = if self.project.loop_region.is_some() {
            None
        } else if let Some(clip) = self.clip_of_edited_pattern() {
            Some(LoopRegion {
                start: clip.start,
                end: clip.start + clip.length,
            })
        } else if let Some(pattern) = self.edited_pattern() {
            Some(LoopRegion {
                start: 0,
                end: pattern.length,
            })
        } else {
            self.set_status("Nothing to loop");
            return;
        };
        let label = if region.is_some() {
            "Loop on"
        } else {
            "Loop off"
        };
        self.edit(label, Edit::SetLoop { region }, None);
    }

    /// `:bars N`: sets the edited pattern's length to `bars` bars. Clips over
    /// the pattern that spanned exactly its old length follow it, and so does a
    /// loop that spanned exactly one of those clips, all in one undo step.
    /// Notes past a shortened end are kept (silent), so lengthening again or
    /// undoing brings them back.
    pub(crate) fn set_pattern_bars(&mut self, bars: u32) {
        let Some(pattern) = self.edited_pattern() else {
            self.set_status("This song has no pattern");
            return;
        };
        let (num, den) = self.project.timing.time_signature;
        let length = bar_ticks(num, den) * i64::from(bars);
        let old = pattern.length;
        if length == old {
            self.set_status(format!("The pattern is already {bars} bars"));
            return;
        }
        let id = pattern.id;
        let mut edits = vec![Edit::SetPatternProps {
            id,
            name: pattern.name.clone(),
            length,
            swing: pattern.swing,
        }];
        edits.extend(self.follow_pattern_length(id, old, length));
        let label = format!("Pattern length: {bars} bars");
        if self.edit(&label, Edit::Group(edits), None) {
            self.move_cursor(0, 0);
        }
    }

    /// The clip and loop edits that make clips of `pattern` spanning exactly
    /// `old` ticks span `new` instead, and move a loop that spanned exactly
    /// one of those clips (the first such clip).
    fn follow_pattern_length(&self, pattern: PatternId, old: Tick, new: Tick) -> Vec<Edit> {
        let followers = self.project.tracks.iter().flat_map(|track| {
            track
                .clips
                .iter()
                .filter(move |c| c.pattern == pattern && c.length == old)
                .map(move |clip| (track.id, clip))
        });
        let mut edits = Vec::new();
        let mut loop_region = None;
        for (track, clip) in followers {
            let span = Some(LoopRegion {
                start: clip.start,
                end: clip.start + old,
            });
            if loop_region.is_none() && self.project.loop_region == span {
                loop_region = Some(LoopRegion {
                    start: clip.start,
                    end: clip.start + new,
                });
            }
            let clip = project::model::Clip {
                length: new,
                ..clip.clone()
            };
            edits.push(Edit::SetClip { track, clip });
        }
        edits.extend(loop_region.map(|region| Edit::SetLoop {
            region: Some(region),
        }));
        edits
    }

    // ---- patch picker ----------------------------------------------------

    pub(crate) fn picker_open(&mut self) {
        let Some(current) = self.edited_patch_spec().map(|p| p.name.clone()) else {
            self.set_status("The track has no patch");
            return;
        };
        let mut items = vec![PatchSpec {
            name: INIT_PATCH_NAME.to_owned(),
            ..PatchSpec::default()
        }];
        items.extend(project::patch::presets::factory());
        let selected = items.iter().position(|p| p.name == current).unwrap_or(0);
        self.ui.picker = Some(Picker { items, selected });
    }

    pub(crate) fn picker_move(&mut self, delta: isize) {
        if let Some(p) = &mut self.ui.picker {
            let last = p.items.len().saturating_sub(1);
            p.selected = p.selected.saturating_add_signed(delta).min(last);
        }
    }

    pub(crate) fn picker_confirm(&mut self) {
        let Some(picker) = self.ui.picker.take() else {
            return;
        };
        let Some(chosen) = picker.items.get(picker.selected) else {
            return;
        };
        let Some(id) = self.edited_patch_spec().map(|p| p.id) else {
            return;
        };
        let patch = PatchSpec {
            id,
            ..chosen.clone()
        };
        let label = format!("Patch: {}", patch.name);
        self.edit(&label, Edit::SetPatch { patch }, None);
    }

    // ---- command line ----------------------------------------------------

    /// Runs the command line and returns to normal mode.
    pub(crate) fn run_command_line(&mut self) {
        let line = std::mem::take(&mut self.ui.command_line);
        self.ui.mode = Mode::Normal;
        match command_line::parse(&line) {
            Ok(None) => {}
            Ok(Some(cmd)) => self.run_command(cmd),
            Err(message) => self.set_status(message),
        }
    }

    fn run_command(&mut self, cmd: CommandLine) {
        match cmd {
            CommandLine::Quit { force } => {
                self.dispatch(if force {
                    crate::Action::QuitForce
                } else {
                    crate::Action::Quit
                });
            }
            CommandLine::Write(path) => self.save(path.map(PathBuf::from)),
            CommandLine::Bars(bars) => self.set_pattern_bars(bars),
            CommandLine::Gate(ms) => self.set_gate(ms),
            CommandLine::AudioRestart => self.dispatch(crate::Action::AudioRestart),
            CommandLine::Bpm(bpm) => {
                let tempo = vec![TempoPoint {
                    tick: 0,
                    bpm: clamp_bpm(bpm),
                }];
                let label = format!("Tempo {} bpm", tempo[0].bpm);
                self.edit(&label, Edit::SetTempo { tempo }, None);
            }
        }
    }

    /// `:gate [MS]`: sets the instrument audition's gate (clamped), or shows it.
    fn set_gate(&mut self, ms: Option<u32>) {
        if let Some(ms) = ms {
            self.gate_ms = ms.clamp(*GATE_RANGE_MS.start(), *GATE_RANGE_MS.end());
        }
        self.set_status(format!("Gate {} ms", self.gate_ms));
    }

    /// Saves to `path`, or to the song's own path. Synchronous: song files are small.
    fn save(&mut self, path: Option<PathBuf>) {
        let Some(path) = path.or_else(|| self.song_path.clone()) else {
            self.set_status("No file name (use :w PATH)");
            return;
        };
        match project::save_project(&path, &self.project) {
            Ok(()) => {
                self.set_status(format!("Saved {}", path.display()));
                self.song_path = Some(path);
                self.dirty = false;
            }
            Err(e) => self.set_status(format!("Save failed: {e}")),
        }
    }

    /// Whether the transport was last told to play.
    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.playing
    }
}
