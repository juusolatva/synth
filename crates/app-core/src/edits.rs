//! Editing: turning user intents into project edits, and edits into engine
//! commands (PLAN.md 2.4, 4.4).

use std::path::PathBuf;

use engine::Command;
use project::dirty::Dirty;
use project::edit::Edit;
use project::ids::{PatternId, Slot, TrackId};
use project::model::{InsertModel, InstrumentRef, LoopRegion, PadSpec, Pattern, TempoPoint, Track};
use project::patch::PatchSpec;
use project::timing::{Tick, bar_len_ticks, bar_ticks};
use project::validate::{clamp_bpm, find_pattern};

use crate::app::{App, Audition, AuditionReq, GATE_RANGE_MS, HOLD_BRIDGE_MS};
use crate::command_line::{self, CommandLine};
use crate::keymap::Mode;
use crate::mixer_inserts::InsertAt;
use crate::ui_model::PickerPurpose;
use crate::view::Screen;

/// The clips of `pattern` spanning `old` ticks, grown to `new` ticks, when
/// that overlaps no other clip as it ends up (decided in start order), and how
/// many could not grow.
fn grow_followers(
    track_clips: &[project::model::Clip],
    pattern: PatternId,
    (old, new): (Tick, Tick),
) -> (Vec<project::model::Clip>, usize) {
    let mut clips = track_clips.to_vec();
    clips.sort_by_key(|c| c.start);
    let (mut grown, mut skipped) = (Vec::new(), 0);
    for i in 0..clips.len() {
        if clips[i].pattern != pattern || clips[i].length != old {
            continue;
        }
        let candidate = project::model::Clip {
            length: new,
            ..clips[i].clone()
        };
        let fits = clips
            .iter()
            .all(|other| other.id == candidate.id || !spans_overlap(other, &candidate));
        if fits {
            clips[i] = candidate.clone();
            grown.push(candidate);
        } else {
            skipped += 1;
        }
    }
    (grown, skipped)
}

/// Whether two clips of one track share some ticks (touching is fine).
fn spans_overlap(a: &project::model::Clip, b: &project::model::Clip) -> bool {
    a.start < b.start.saturating_add(b.length) && b.start < a.start.saturating_add(a.length)
}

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

    /// The patch of the edited track: the synth's, or the current pad's.
    pub(crate) fn edited_patch_spec(&self) -> Option<&PatchSpec> {
        let id = match self.edited_track()?.instrument {
            InstrumentRef::Synth(id) => id,
            InstrumentRef::DrumKit(_) => self.current_pad()?.patch(),
        };
        self.project.patch(id)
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

    /// Length of a bar in ticks.
    pub(crate) fn bar_ticks(&self) -> Tick {
        bar_len_ticks(self.project.timing.time_signature)
    }

    // ---- keeping the UI valid --------------------------------------------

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
        let last_row = self.project.tracks.len().saturating_sub(1);
        self.ui.arr.row = self.ui.arr.row.min(last_row);
        // A scrolled or pinned view may leave the cursor row above the top.
        let top_limit = if self.scroll_frozen() {
            last_row
        } else {
            self.ui.arr.row
        };
        self.ui.arr.row_top = self.ui.arr.row_top.min(top_limit);
        self.revalidate_mixer();
        self.auto_follow_effect();
        self.sync_track_to_row();
        self.revalidate_channel();
        let last = self.cursor_clamp_max();
        self.ui.roll.cursor_tick = self.ui.roll.cursor_tick.clamp(0, last);
        if let Some((tick, _)) = &mut self.ui.roll.anchor {
            *tick = (*tick).clamp(0, last);
        }
        if !self.scroll_frozen() {
            self.ensure_cursor_visible();
            self.ensure_arr_visible();
        }
        let rows = self.edited_rows().count();
        self.ui.instrument.row = self.ui.instrument.row.min(rows.saturating_sub(1));
        self.instrument_fit_list();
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
        self.leave_visual();
        self.ui.pattern = Some(ids[next]);
        if self.ui.screen != Screen::Arrangement {
            self.ui.track = self.rederived_track();
            self.arr_row_to_edited_track();
        }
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
        let label = &self.edit_label(label, &edit);
        match self
            .project
            .edit(&mut self.history, label, edit, coalesce, self.now_ms)
        {
            Ok(dirty) => {
                self.project_changed(&dirty);
                true
            }
            Err(e) => {
                self.set_error(format!("{label}: {e}"));
                false
            }
        }
    }

    /// `label`, led by the pad's or sound's name for a channel edit, so that
    /// undoing it from another pad still says what it changes.
    fn edit_label(&self, label: &str, edit: &Edit) -> String {
        let patch = match edit {
            Edit::SetPadChoke { kit, note, .. } => {
                let pads = self.project.kit(*kit).map(|k| k.pads.iter());
                pads.and_then(|mut p| p.find(|p| p.note == *note))
                    .map(PadSpec::patch)
            }
            _ => edit.channel(),
        };
        match patch.and_then(|p| self.project.patch(p)) {
            Some(patch) => format!("{}: {label}", patch.name),
            None => label.to_owned(),
        }
    }

    pub(crate) fn undo(&mut self) {
        self.leave_visual();
        let under_editor = self.close_insert_editor();
        let label = self.history.undo_label().map(str::to_owned);
        match self.history.undo(&mut self.project) {
            None => self.set_status("Nothing to undo"),
            Some(Ok(dirty)) => {
                // First, so that a lane the step takes over is said instead.
                self.set_status(format!("Undo: {}", label.unwrap_or_default()));
                self.project_changed(&dirty);
            }
            Some(Err(e)) => self.set_error(format!("Undo failed: {e}")),
        }
        self.keep_insert_editor(under_editor);
    }

    pub(crate) fn redo(&mut self) {
        self.leave_visual();
        let under_editor = self.close_insert_editor();
        let label = self.history.redo_label().map(str::to_owned);
        let patterns = self.project.patterns.iter().map(|p| p.id).collect();
        match self.history.redo(&mut self.project) {
            None => self.set_status("Nothing to redo"),
            Some(Ok(dirty)) => {
                self.set_status(format!("Redo: {}", label.unwrap_or_default()));
                self.project_changed(&dirty);
                self.select_restored_drum_pattern(&patterns);
            }
            Some(Err(e)) => self.set_error(format!("Redo failed: {e}")),
        }
        self.keep_insert_editor(under_editor);
    }

    /// The insert editor addresses an insert by index, which undo or redo
    /// may move or remove. The Mixer's closes at once; the Channel page's
    /// stays for [`App::keep_insert_editor`] to judge, with the inserts it
    /// is on.
    fn close_insert_editor(&mut self) -> Option<Vec<InsertModel>> {
        if self.channel_patch().is_some() {
            return self.channel_editor_chain();
        }
        self.chain_close_editor();
        None
    }

    fn keep_insert_editor(&mut self, before: Option<Vec<InsertModel>>) {
        if let Some(before) = before {
            self.keep_channel_editor(&before);
        }
    }

    fn project_changed(&mut self, dirty: &Dirty) {
        self.dirty = true;
        self.note_change();
        self.revalidate_ui();
        self.translate(dirty);
    }

    // ---- auditions -------------------------------------------------------

    /// Sounds a note for its gate, if audio runs and the transport is stopped
    /// (a note played by hand also sounds during playback). Returns whether
    /// the note sounds.
    pub(crate) fn audition(&mut self, req: AuditionReq) -> bool {
        let held_back = self.playing && !req.live;
        if held_back || self.engine_rate().is_none() {
            return false;
        }
        let Some(track) = self.audition_slot(req.live) else {
            return false;
        };
        let (pitch, vel) = (req.pitch, req.vel);
        let now_ms = self.now_ms;
        let sounding = self
            .auditions
            .iter_mut()
            .find(|a| a.pitch == pitch && a.track == track);
        match sounding {
            Some(a) => {
                if req.retrigger {
                    self.outbox.push(Command::NoteOn { track, pitch, vel });
                }
                a.off_at_ms = next_off_at_ms(a, &req, now_ms);
                a.held = !req.retrigger;
                a.live = req.live;
            }
            None => {
                self.outbox.push(Command::NoteOn { track, pitch, vel });
                self.auditions.push(Audition {
                    pitch,
                    track,
                    off_at_ms: now_ms + u64::from(first_gate_ms(&req)),
                    held: !req.retrigger,
                    live: req.live,
                });
            }
        }
        true
    }

    /// The track slot an audition sounds on: a note played by hand stays on
    /// the recorded track.
    fn audition_slot(&self, live: bool) -> Option<u8> {
        let track = if live {
            self.play_track()
        } else {
            self.edited_track()
        };
        track.map(|t| t.slot.0)
    }

    // ---- loop and pattern length -----------------------------------------

    pub(crate) fn toggle_loop(&mut self) {
        let region = if self.project.loop_region.is_some() {
            None
        } else if let Some(clip) = self.loop_clip() {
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

    /// The clip `Ctrl-l` loops: the one under the arrangement cursor on the
    /// Arrangement screen, else the first clip of the edited pattern.
    fn loop_clip(&self) -> Option<&project::model::Clip> {
        let under = (self.ui.screen == Screen::Arrangement)
            .then(|| self.clip_under_arr_cursor())
            .flatten();
        under.or_else(|| self.clip_of_edited_pattern())
    }

    /// `:bars N`: sets the edited pattern's length to `bars` bars. Clips over
    /// the pattern that spanned exactly its old length follow it, and so does a
    /// loop that spanned exactly one of those clips, all in one undo step.
    /// Notes past a shortened end are kept (silent), so lengthening again or
    /// undoing brings them back.
    pub(crate) fn set_pattern_bars(&mut self, bars: u32) {
        let Some(pattern) = self.edited_pattern() else {
            self.set_error("This song has no pattern");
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
        let (follow, skipped) = self.follow_pattern_length(id, old, length);
        edits.extend(follow);
        let label = format!("Pattern length: {bars} bars");
        if self.edit(&label, Edit::Group(edits), None) {
            self.move_cursor(0, 0);
            self.report_pattern_length_effects(&label, skipped);
        }
    }

    /// Adds to the status how many notes lie past the edited pattern's end
    /// (they are kept but silent) and how many clips could not follow.
    fn report_pattern_length_effects(&mut self, label: &str, skipped: usize) {
        let past = self.edited_pattern().map_or(0, |p| {
            p.notes.iter().filter(|n| n.start >= p.length).count()
        });
        let mut message = label.to_owned();
        if past > 0 {
            message.push_str(&format!("; {past} notes are past the new end"));
        }
        if skipped > 0 {
            message.push_str(&format!("; {skipped} clips not extended"));
        }
        if message != label {
            self.set_status(message);
        }
    }

    /// The clip and loop edits that make clips of `pattern` spanning exactly
    /// `old` ticks span `new` instead, and move a loop that spanned exactly
    /// one of those clips (the first such clip). A clip whose longer span
    /// would overlap another clip of its track (as that clip ends up) stays
    /// as it is; the second value counts those.
    fn follow_pattern_length(
        &self,
        pattern: PatternId,
        old: Tick,
        new: Tick,
    ) -> (Vec<Edit>, usize) {
        let mut edits = Vec::new();
        let mut skipped = 0;
        let mut grown_all = Vec::new();
        for track in &self.project.tracks {
            let (grown, left) = grow_followers(&track.clips, pattern, (old, new));
            skipped += left;
            edits.extend(grown.iter().map(|clip| Edit::SetClip {
                track: track.id,
                clip: clip.clone(),
            }));
            grown_all.extend(grown);
        }
        let old_loop = |c: &project::model::Clip| {
            Some(LoopRegion {
                start: c.start,
                end: c.start + old,
            }) == self.project.loop_region
        };
        let moved_loop = grown_all.iter().find(|c| old_loop(c)).map(|c| LoopRegion {
            start: c.start,
            end: c.start + new,
        });
        edits.extend(moved_loop.map(|region| Edit::SetLoop {
            region: Some(region),
        }));
        (edits, skipped)
    }

    // ---- picker ----------------------------------------------------------

    pub(crate) fn picker_move(&mut self, delta: isize) {
        if let Some(p) = &mut self.ui.picker {
            let last = p.items.len().saturating_sub(1);
            p.selected = p.selected.saturating_add_signed(delta).min(last);
        }
    }

    pub(crate) fn picker_cancel(&mut self) {
        self.ui.picker = None;
        self.clear_sound_status();
    }

    pub(crate) fn picker_confirm(&mut self) {
        if self.unreadable_picked() {
            return;
        }
        let Some(picker) = self.ui.picker.take() else {
            return;
        };
        self.clear_sound_status();
        match picker.purpose {
            PickerPurpose::Patch(choices) => self.patch_picked(choices, picker.selected),
            PickerPurpose::Chain(choices) => self.chain_picked(&choices, picker.selected),
            PickerPurpose::InsertKind(strip) => self.mixer_insert_picked(strip, picker.selected),
            PickerPurpose::SendTarget(strip) => self.mixer_send_picked(strip, picker.selected),
            PickerPurpose::Sidechain { strip, index } => {
                let at = InsertAt { strip, index };
                self.mixer_sidechain_picked(at, picker.selected);
            }
            PickerPurpose::Automation { track, targets } => {
                if let Some(target) = targets.into_iter().nth(picker.selected) {
                    self.auto_picked(track, target);
                }
            }
            PickerPurpose::ModName(_) => self.mod_name_picked(picker.selected),
        }
    }

    // ---- command line ----------------------------------------------------

    /// Runs the command line and returns to normal mode.
    pub(crate) fn run_command_line(&mut self) {
        let line = std::mem::take(&mut self.ui.command_line);
        self.ui.mode = Mode::Normal;
        match command_line::parse(&line) {
            Ok(None) => {}
            Ok(Some(cmd)) => self.run_command(cmd),
            Err(message) => self.set_error(message),
        }
    }

    fn run_command(&mut self, cmd: CommandLine) {
        match cmd {
            CommandLine::Quit { force: true } => self.quit(true),
            CommandLine::Quit { force: false } => self.dispatch(crate::Action::Quit),
            CommandLine::Write { path, force } => {
                self.write(path.map(PathBuf::from), force);
            }
            CommandLine::WriteQuit => self.write_quit(),
            CommandLine::Edit { path, force } => self.edit_file(path.map(PathBuf::from), force),
            CommandLine::New { force } => self.new_song_command(force),
            CommandLine::Bars(bars) => self.set_pattern_bars(bars),
            CommandLine::Gate(ms) => self.set_gate(ms),
            CommandLine::Octave(octave) => self.set_octave(octave),
            CommandLine::Track => self.new_track(),
            CommandLine::NewPattern(bars) => self.new_pattern(bars),
            CommandLine::ClonePattern => self.clone_pattern(),
            CommandLine::DeleteTrack => self.delete_track(),
            CommandLine::Name(name) => self.rename_pattern(&name),
            CommandLine::TrackName(name) => self.rename_track(&name),
            CommandLine::Return(name) => self.new_return(name),
            CommandLine::DeleteReturn => self.delete_return(None),
            CommandLine::ReturnName(name) => self.rename_return(&name),
            CommandLine::PanLaw(law) => self.set_pan_law(law),
            CommandLine::AudioRestart => self.dispatch(crate::Action::AudioRestart),
            CommandLine::Mouse(on) => self.mouse_command(on),
            CommandLine::Midi(on) => self.midi_command(on),
            CommandLine::Record(command) => self.record_command(command),
            CommandLine::Export(request) => self.export_command(request),
            CommandLine::ExportCancel => self.cancel_export(),
            CommandLine::Bpm(bpm) => self.set_bpm(bpm),
        }
    }

    /// `:bpm N`: sets the tempo at tick 0 and keeps the later tempo points.
    fn set_bpm(&mut self, bpm: f32) {
        let tempo = tempo_with_start_bpm(&self.project.timing.tempo, clamp_bpm(bpm));
        let label = format!("Tempo {} bpm", tempo[0].bpm);
        self.edit(&label, Edit::SetTempo { tempo }, None);
    }

    /// `:gate [MS]`: sets the instrument audition's gate (clamped), or shows it.
    fn set_gate(&mut self, ms: Option<u32>) {
        if let Some(ms) = ms {
            self.gate_ms = ms.clamp(*GATE_RANGE_MS.start(), *GATE_RANGE_MS.end());
        }
        self.set_status(format!("Gate {} ms", self.gate_ms));
    }

    /// Whether the transport was last told to play.
    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.playing
    }
}

/// `tempo` with the tick-0 point set to `bpm` (inserted when missing).
fn tempo_with_start_bpm(tempo: &[TempoPoint], bpm: f32) -> Vec<TempoPoint> {
    let mut out = tempo.to_vec();
    match out.iter_mut().find(|p| p.tick == 0) {
        Some(start) => start.bpm = bpm,
        None => out.insert(0, TempoPoint { tick: 0, bpm }),
    }
    out
}

/// The note-off time of a sounding audition after `req`. A step toggle
/// restarts the note with its own gate. A held key's repeat only extends the
/// note (the first gate may be the longer hold bridge); a held key that takes
/// over a step preview starts its hold, so it gets the bridge too.
fn next_off_at_ms(a: &Audition, req: &AuditionReq, now_ms: u64) -> u64 {
    if req.retrigger {
        now_ms + u64::from(req.gate_ms)
    } else if a.held {
        a.off_at_ms.max(now_ms + u64::from(req.gate_ms))
    } else {
        a.off_at_ms.max(now_ms + u64::from(first_gate_ms(req)))
    }
}

/// How long a new audition sounds before its first repeat must arrive: a
/// held-key audition lasts at least [`HOLD_BRIDGE_MS`], so the desktop's key
/// repeat delay does not end it (a step toggle keeps its own short gate).
fn first_gate_ms(req: &AuditionReq) -> u32 {
    if req.retrigger {
        req.gate_ms
    } else {
        req.gate_ms.max(HOLD_BRIDGE_MS)
    }
}
