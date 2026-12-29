//! Edits: every change to a [`Project`] goes through [`Project::apply`]
//! (PLAN.md 4.4).
//!
//! `apply` validates with the same rules as loading a file (numbers are
//! clamped, structure is checked), changes the project, and returns the
//! inverse edit plus a [`Dirty`] describing what changed. An edit that fails
//! leaves the project unchanged.
//!
//! Ids of new things are chosen by the caller ([`Project::alloc_id`],
//! [`Project::alloc_session_id`], [`Project::free_slot`]) and stored in the
//! edit, so an edit can be replayed and its inverse restores the same ids.
//!
//! Orders that edits keep (load establishes them too): patches and patterns
//! are sorted by id, clips by start tick, notes by [`Note::sort_key`], and
//! tracks are in display order (their slots never change).

use std::collections::BTreeSet;
use std::fmt;

use crate::automation::{
    AutoLane, LaneTarget, check_no_lanes, check_track_lanes, normalize_track_lanes,
};
use crate::dirty::{Dirty, MixerOp, StripFlag, StripParam};
use crate::edit_kit::TrackProps;
use crate::ids::{
    ClipId, KitId, MAX_TRACKS, NoteId, PatchId, PatternId, ReturnId, Slot, StripId, TrackId,
};
use crate::model::{
    Clip, HIGH_ID, InsertModel, InstrumentRef, KitSpec, LimiterModel, LoopRegion, Meta, MixerModel,
    Note, Output, PanLaw, Pattern, Project, ReturnModel, SendModel, SidechainModel, StripModel,
    TempoPoint, Track,
};
use crate::patch::PatchSpec;
use crate::patch_param::PatchParamId;
use crate::routing::build_routing;
use crate::timing::Tick;
use crate::validate::{
    MAX_TICK, assign_return_slots, check_insert_count, check_loop, check_overlaps,
    check_return_rules, check_strip_limits, check_strip_refs, check_tempo, clamp_bpm, clamp_clip,
    clamp_master, clamp_note, clamp_pattern_props, clamp_return_strip, clamp_strip,
    return_slots_usable, time_signature_ok,
};

/// One small change to a project. See the module docs.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Adds a note, keeping the pattern sorted. The id must be unused.
    AddNote {
        pattern: PatternId,
        note: Note,
    },
    RemoveNote {
        pattern: PatternId,
        id: NoteId,
    },
    /// Replaces the note with the same id.
    SetNote {
        pattern: PatternId,
        note: Note,
    },
    /// Adds a clip. It must name an existing pattern and not overlap another clip.
    AddClip {
        track: TrackId,
        clip: Clip,
    },
    RemoveClip {
        track: TrackId,
        id: ClipId,
    },
    /// Replaces the clip with the same id.
    SetClip {
        track: TrackId,
        clip: Clip,
    },
    AddPattern {
        pattern: Pattern,
    },
    /// Fails while any clip uses the pattern.
    RemovePattern {
        id: PatternId,
    },
    SetPatternProps {
        id: PatternId,
        name: String,
        length: Tick,
        swing: f32,
    },
    /// Inserts `track` at display position `index`. The track carries its
    /// slot, which must be free (see [`Project::free_slot`]).
    AddTrack {
        index: usize,
        track: Track,
    },
    /// Fails while another strip uses the track as a sidechain source.
    RemoveTrack {
        id: TrackId,
    },
    MoveTrack {
        from: usize,
        to: usize,
    },
    /// The instrument must name an existing patch or kit.
    SetTrackProps {
        id: TrackId,
        name: String,
        color: u8,
        instrument: InstrumentRef,
        armed: bool,
    },
    /// Replaces a track's whole strip (coarse; the finer mixer edits below
    /// are what the UI uses).
    SetStrip {
        track: TrackId,
        strip: StripModel,
    },
    AddPatch {
        patch: PatchSpec,
    },
    /// Fails while a track or a drum pad uses the patch.
    RemovePatch {
        id: PatchId,
    },
    /// Replaces the patch with the same id.
    SetPatch {
        patch: PatchSpec,
    },
    /// Sets one synth parameter of a patch (a knob). The value is clamped by
    /// its [`PatchParamDesc`](crate::patch_param::PatchParamDesc), so the
    /// inverse restores the old value. Marks a [`MixerOp::PatchParam`], not
    /// `dirty.patches`.
    SetPatchParam {
        patch: PatchId,
        id: PatchParamId,
        value: f32,
    },
    /// Sets the choke group of the kit's pad on `note`, clamped to
    /// [`MAX_CHOKE`](crate::model::MAX_CHOKE). Marks a [`MixerOp::PadChoke`],
    /// which recompiles nothing.
    SetPadChoke {
        kit: KitId,
        note: u8,
        choke: u8,
    },
    /// Adds a drum kit, clamped and with its pads sorted like a load. It has
    /// 1 to 16 pads on different notes, each naming an existing patch.
    AddKit {
        kit: KitSpec,
    },
    /// Fails while a track uses the kit.
    RemoveKit {
        id: KitId,
    },
    SetTempo {
        tempo: Vec<TempoPoint>,
    },
    SetTimeSignature {
        sig: (u8, u8),
    },
    SetLoop {
        region: Option<LoopRegion>,
    },
    SetMeta {
        meta: Meta,
    },
    /// Replaces the whole mixer (returns and master), checked like a load. The
    /// finer mixer edits below are what the UI uses for single changes.
    SetMixer {
        mixer: MixerModel,
    },
    /// Sets a strip parameter. The master accepts only `FaderDb`.
    SetStripParam {
        target: StripId,
        param: StripParam,
        value: f32,
    },
    /// Sets mute or solo on a track or return.
    SetStripFlag {
        target: StripId,
        flag: StripFlag,
        value: bool,
    },
    /// `None` = the default of the strip's kind.
    SetSoloSafe {
        target: StripId,
        value: Option<bool>,
    },
    SetOutput {
        track: TrackId,
        output: Output,
    },
    /// Inserts at position `index` (`index == len` appends).
    AddInsert {
        target: StripId,
        index: usize,
        insert: InsertModel,
    },
    RemoveInsert {
        target: StripId,
        index: usize,
    },
    MoveInsert {
        target: StripId,
        from: usize,
        to: usize,
    },
    /// `None` removes the key.
    SetInsertParam {
        target: StripId,
        index: usize,
        key: String,
        value: Option<f32>,
    },
    SetInsertBypass {
        target: StripId,
        index: usize,
        bypass: bool,
    },
    SetInsertSidechain {
        target: StripId,
        index: usize,
        sidechain: Option<SidechainModel>,
    },
    /// At most one send per return. Sends belong to a track or a channel.
    AddSend {
        target: StripId,
        index: usize,
        send: SendModel,
    },
    RemoveSend {
        target: StripId,
        index: usize,
    },
    /// Replaces the send at `index`; `send.to` must not change.
    SetSend {
        target: StripId,
        index: usize,
        send: SendModel,
    },
    /// Inserts a return at display position `index`. It carries its slot,
    /// which must be free (see [`Project::free_return_slot`]).
    AddReturn {
        index: usize,
        ret: ReturnModel,
    },
    /// Fails while any send names the return.
    RemoveReturn {
        id: ReturnId,
    },
    SetReturnName {
        id: ReturnId,
        name: String,
    },
    SetPanLaw {
        law: PanLaw,
    },
    SetMasterLimiter {
        limiter: LimiterModel,
    },
    /// Replaces the automation lane of `target` on a track; `None` removes
    /// it. See [`crate::automation`].
    SetLane {
        track: TrackId,
        target: LaneTarget,
        lane: Option<AutoLane>,
    },
    /// Applied in order; all or nothing.
    Group(Vec<Edit>),
}

/// Why an edit was refused. The project is unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    /// A target does not exist.
    Missing(String),
    /// An id is already taken.
    Duplicate(String),
    /// The target is still used by something else.
    InUse(String),
    /// The result would break a structural rule or the arguments are out of range.
    Invalid(String),
}

/// The id [`Project::alloc_id`] can never move past, so no edit may use it:
/// `next_id` would stay on it and hand out an id that is already taken.
const RESERVED_ID: u32 = u32::MAX;

fn reject_reserved_id(edit: &Edit) -> Result<(), EditError> {
    let (kind, id) = match edit {
        Edit::AddTrack { track, .. } if track.lane_returns().any(|r| r.0 == RESERVED_ID) => {
            ("return", RESERVED_ID)
        }
        Edit::SetLane {
            target: LaneTarget::Track(param),
            ..
        } => ("return", param.send().map_or(0, |r| r.0)),
        Edit::AddTrack { track, .. } => ("track", track.id.0),
        Edit::AddPattern { pattern } => ("pattern", pattern.id.0),
        Edit::AddPatch { patch } => ("patch", patch.id.0),
        Edit::AddKit { kit } => ("kit", kit.id.0),
        Edit::AddReturn { ret, .. } => ("return", ret.id.0),
        Edit::SetMixer { mixer } => (
            "return",
            mixer.returns.iter().map(|r| r.id.0).max().unwrap_or(0),
        ),
        _ => return Ok(()),
    };
    if id == RESERVED_ID {
        return Err(EditError::Invalid(format!("{kind} id {id} is reserved")));
    }
    Ok(())
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(m) => write!(f, "not found: {m}"),
            Self::Duplicate(m) => write!(f, "already exists: {m}"),
            Self::InUse(m) => write!(f, "still in use: {m}"),
            Self::Invalid(m) => write!(f, "invalid edit: {m}"),
        }
    }
}

impl std::error::Error for EditError {}

/// An applied edit: its inverse and what it touched.
pub type Applied = Result<(Edit, Dirty), EditError>;

pub(crate) fn track_dirty(id: TrackId) -> Dirty {
    Dirty {
        tracks: BTreeSet::from([id]),
        ..Dirty::default()
    }
}

pub(crate) fn problems_to_result(problems: Vec<String>) -> Result<(), EditError> {
    if problems.is_empty() {
        Ok(())
    } else {
        Err(EditError::Invalid(problems.join("; ")))
    }
}

impl Project {
    /// The lowest slot no track uses, or `None` with [`MAX_TRACKS`] tracks.
    #[must_use]
    pub fn free_slot(&self) -> Option<Slot> {
        (0..MAX_TRACKS)
            .filter_map(|i| u8::try_from(i).ok())
            .find(|i| self.tracks.iter().all(|t| t.slot.0 != *i))
            .map(Slot)
    }

    /// Applies `edit` and returns its inverse and the parts it dirtied. On an
    /// error the project is unchanged.
    pub fn apply(&mut self, edit: Edit) -> Applied {
        reject_reserved_id(&edit)?;
        match edit {
            Edit::AddNote { pattern, note } => self.add_note(pattern, note),
            Edit::RemoveNote { pattern, id } => self.remove_note(pattern, id),
            Edit::SetNote { pattern, note } => self.set_note(pattern, note),
            Edit::AddClip { track, clip } => self.add_clip(track, clip),
            Edit::RemoveClip { track, id } => self.remove_clip(track, id),
            Edit::SetClip { track, clip } => self.set_clip(track, clip),
            Edit::AddPattern { pattern } => self.add_pattern(pattern),
            Edit::RemovePattern { id } => self.remove_pattern(id),
            Edit::SetPatternProps {
                id,
                name,
                length,
                swing,
            } => self.set_pattern_props(id, name, length, swing),
            Edit::AddTrack { index, track } => self.routed(|p| p.add_track(index, track)),
            Edit::RemoveTrack { id } => self.remove_track(id),
            Edit::MoveTrack { from, to } => self.move_track(from, to),
            Edit::SetTrackProps {
                id,
                name,
                color,
                instrument,
                armed,
            } => self.set_track_props(TrackProps {
                id,
                name,
                color,
                instrument,
                armed,
            }),
            Edit::SetStrip { track, strip } => {
                self.marking_lanes(|p| p.routed(|p| p.set_strip(track, strip)))
            }
            Edit::AddPatch { patch } => self.add_patch(patch),
            Edit::RemovePatch { id } => self.remove_patch(id),
            Edit::SetPatch { patch } => self.set_patch(patch),
            Edit::SetPatchParam { patch, id, value } => self.set_patch_param(patch, id, value),
            Edit::SetPadChoke { kit, note, choke } => self.set_pad_choke(kit, note, choke),
            Edit::AddKit { kit } => self.add_kit(kit),
            Edit::RemoveKit { id } => self.remove_kit(id),
            Edit::SetTempo { tempo } => self.set_tempo(tempo),
            Edit::SetTimeSignature { sig } => self.set_time_signature(sig),
            Edit::SetLoop { region } => self.set_loop(region),
            Edit::SetMeta { meta } => {
                let old = std::mem::replace(&mut self.meta, meta);
                Ok((Edit::SetMeta { meta: old }, Dirty::default()))
            }
            Edit::SetMixer { mixer } => self.marking_lanes(|p| p.set_mixer(mixer)),
            Edit::SetLane {
                track,
                target,
                lane,
            } => self.set_lane(track, target, lane),
            Edit::Group(edits) => self.apply_group(edits),
            moving @ (Edit::AddInsert { .. }
            | Edit::RemoveInsert { .. }
            | Edit::MoveInsert { .. }
            | Edit::AddSend { .. }
            | Edit::RemoveSend { .. }
            | Edit::SetSend { .. }
            | Edit::AddReturn { .. }
            | Edit::RemoveReturn { .. }) => self.marking_lanes(|p| p.apply_mixer(moving)),
            mixer_edit => self.apply_mixer(mixer_edit),
        }
    }

    /// Runs `edit`, then the routing check (PLAN.md 5.8); on a routing error
    /// the edit is undone by applying its own inverse.
    pub(crate) fn routed(&mut self, edit: impl FnOnce(&mut Self) -> Applied) -> Applied {
        let (inverse, dirty) = edit(self)?;
        if let Err(e) = build_routing(self) {
            let undone = self.apply(inverse);
            debug_assert!(undone.is_ok(), "rolling back a routing error failed");
            return Err(EditError::Invalid(e.to_string()));
        }
        Ok((inverse, dirty))
    }

    fn apply_group(&mut self, edits: Vec<Edit>) -> Applied {
        let mut inverses = Vec::with_capacity(edits.len());
        let mut dirty = Dirty::default();
        for edit in edits {
            match self.apply(edit) {
                Ok((inverse, d)) => {
                    inverses.push(inverse);
                    dirty.merge(d);
                }
                Err(e) => {
                    for inverse in inverses.into_iter().rev() {
                        let undone = self.apply(inverse);
                        debug_assert!(undone.is_ok(), "rolling back a group failed");
                    }
                    return Err(e);
                }
            }
        }
        inverses.reverse();
        Ok((Edit::Group(inverses), dirty))
    }

    // ---- lookups ----

    pub(crate) fn track_index(&self, id: TrackId) -> Result<usize, EditError> {
        self.tracks
            .iter()
            .position(|t| t.id == id)
            .ok_or_else(|| EditError::Missing(format!("track {}", id.0)))
    }

    fn pattern_index(&self, id: PatternId) -> Result<usize, EditError> {
        self.patterns
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| EditError::Missing(format!("pattern {}", id.0)))
    }

    pub(crate) fn patch_index(&self, id: PatchId) -> Result<usize, EditError> {
        self.patches
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| EditError::Missing(format!("patch {}", id.0)))
    }

    /// Tracks with a clip of `pattern`.
    fn tracks_using(&self, pattern: PatternId) -> Dirty {
        Dirty {
            tracks: self
                .tracks
                .iter()
                .filter(|t| t.clips.iter().any(|c| c.pattern == pattern))
                .map(|t| t.id)
                .collect(),
            ..Dirty::default()
        }
    }

    fn note_id_taken(&self, id: NoteId) -> bool {
        self.patterns
            .iter()
            .any(|p| p.notes.iter().any(|n| n.id == id))
    }

    fn clip_id_taken(&self, id: ClipId) -> bool {
        self.tracks
            .iter()
            .any(|t| t.clips.iter().any(|c| c.id == id))
    }

    fn bump_session_id(&mut self, used: u64) {
        self.next_session_id = self.next_session_id.max(used.saturating_add(1));
    }

    /// Moves `next_id` off `used`, the id of something that is already in the
    /// project.
    pub(crate) fn bump_id(&mut self, used: u32) {
        if used < self.next_id {
            return;
        }
        if used < HIGH_ID {
            self.next_id = used + 1;
        } else {
            self.recompute_next_id();
        }
    }

    // ---- notes ----

    fn add_note(&mut self, pattern: PatternId, mut note: Note) -> Applied {
        let pi = self.pattern_index(pattern)?;
        clamp_note(&mut note);
        if self.note_id_taken(note.id) {
            return Err(EditError::Duplicate(format!("note id {}", note.id.0)));
        }
        let id = note.id;
        let notes = &mut self.patterns[pi].notes;
        let at = notes.partition_point(|n| n.sort_key() <= note.sort_key());
        notes.insert(at, note);
        self.bump_session_id(id.0);
        Ok((Edit::RemoveNote { pattern, id }, self.tracks_using(pattern)))
    }

    fn remove_note(&mut self, pattern: PatternId, id: NoteId) -> Applied {
        let pi = self.pattern_index(pattern)?;
        let ni = self.patterns[pi]
            .notes
            .iter()
            .position(|n| n.id == id)
            .ok_or_else(|| EditError::Missing(format!("note {}", id.0)))?;
        let note = self.patterns[pi].notes.remove(ni);
        Ok((Edit::AddNote { pattern, note }, self.tracks_using(pattern)))
    }

    fn set_note(&mut self, pattern: PatternId, mut note: Note) -> Applied {
        let pi = self.pattern_index(pattern)?;
        clamp_note(&mut note);
        let notes = &mut self.patterns[pi].notes;
        let ni = notes
            .iter()
            .position(|n| n.id == note.id)
            .ok_or_else(|| EditError::Missing(format!("note {}", note.id.0)))?;
        let old = notes.remove(ni);
        let at = notes.partition_point(|n| n.sort_key() <= note.sort_key());
        notes.insert(at, note);
        Ok((
            Edit::SetNote { pattern, note: old },
            self.tracks_using(pattern),
        ))
    }

    // ---- clips ----

    /// Checks a clip against its track: pattern exists, no overlap with the
    /// other clips (`skip` is the clip being replaced).
    fn check_clip_fits(
        &self,
        track: &Track,
        clip: &Clip,
        skip: Option<ClipId>,
    ) -> Result<(), EditError> {
        self.pattern_index(clip.pattern)?;
        let mut clips: Vec<Clip> = track
            .clips
            .iter()
            .filter(|c| Some(c.id) != skip)
            .cloned()
            .collect();
        clips.push(clip.clone());
        let mut problems = Vec::new();
        check_overlaps(&track.name, &clips, &mut problems);
        problems_to_result(problems)
    }

    fn add_clip(&mut self, track: TrackId, mut clip: Clip) -> Applied {
        let ti = self.track_index(track)?;
        clamp_clip(&mut clip);
        if self.clip_id_taken(clip.id) {
            return Err(EditError::Duplicate(format!("clip id {}", clip.id.0)));
        }
        self.check_clip_fits(&self.tracks[ti], &clip, None)?;
        let id = clip.id;
        let clips = &mut self.tracks[ti].clips;
        let at = clips.partition_point(|c| c.start <= clip.start);
        clips.insert(at, clip);
        self.bump_session_id(id.0);
        Ok((Edit::RemoveClip { track, id }, track_dirty(track)))
    }

    fn remove_clip(&mut self, track: TrackId, id: ClipId) -> Applied {
        let ti = self.track_index(track)?;
        let ci = self.tracks[ti]
            .clips
            .iter()
            .position(|c| c.id == id)
            .ok_or_else(|| EditError::Missing(format!("clip {}", id.0)))?;
        let clip = self.tracks[ti].clips.remove(ci);
        Ok((Edit::AddClip { track, clip }, track_dirty(track)))
    }

    fn set_clip(&mut self, track: TrackId, mut clip: Clip) -> Applied {
        let ti = self.track_index(track)?;
        clamp_clip(&mut clip);
        let ci = self.tracks[ti]
            .clips
            .iter()
            .position(|c| c.id == clip.id)
            .ok_or_else(|| EditError::Missing(format!("clip {}", clip.id.0)))?;
        self.check_clip_fits(&self.tracks[ti], &clip, Some(clip.id))?;
        let clips = &mut self.tracks[ti].clips;
        let old = clips.remove(ci);
        let at = clips.partition_point(|c| c.start <= clip.start);
        clips.insert(at, clip);
        Ok((Edit::SetClip { track, clip: old }, track_dirty(track)))
    }

    // ---- patterns ----

    fn add_pattern(&mut self, mut pattern: Pattern) -> Applied {
        if self.patterns.iter().any(|p| p.id == pattern.id) {
            return Err(EditError::Duplicate(format!("pattern {}", pattern.id.0)));
        }
        clamp_pattern_props(&mut pattern.length, &mut pattern.swing);
        pattern.notes.iter_mut().for_each(clamp_note);
        pattern.sort_notes();
        let mut seen = BTreeSet::new();
        for n in &pattern.notes {
            if !seen.insert(n.id) || self.note_id_taken(n.id) {
                return Err(EditError::Duplicate(format!("note id {}", n.id.0)));
            }
        }
        let max_note = pattern.notes.iter().map(|n| n.id.0).max();
        let id = pattern.id;
        let at = self.patterns.partition_point(|p| p.id < id);
        self.patterns.insert(at, pattern);
        self.bump_id(id.0);
        if let Some(m) = max_note {
            self.bump_session_id(m);
        }
        Ok((Edit::RemovePattern { id }, Dirty::default()))
    }

    fn remove_pattern(&mut self, id: PatternId) -> Applied {
        let pi = self.pattern_index(id)?;
        if let Some(t) = self
            .tracks
            .iter()
            .find(|t| t.clips.iter().any(|c| c.pattern == id))
        {
            return Err(EditError::InUse(format!(
                "pattern {} is used by a clip on track \"{}\"",
                id.0, t.name
            )));
        }
        let pattern = self.patterns.remove(pi);
        Ok((Edit::AddPattern { pattern }, Dirty::default()))
    }

    fn set_pattern_props(
        &mut self,
        id: PatternId,
        name: String,
        mut length: Tick,
        mut swing: f32,
    ) -> Applied {
        let pi = self.pattern_index(id)?;
        clamp_pattern_props(&mut length, &mut swing);
        let pat = &mut self.patterns[pi];
        let inverse = Edit::SetPatternProps {
            id,
            name: std::mem::replace(&mut pat.name, name),
            length: std::mem::replace(&mut pat.length, length),
            swing: std::mem::replace(&mut pat.swing, swing),
        };
        Ok((inverse, self.tracks_using(id)))
    }

    // ---- tracks ----

    pub(crate) fn mixer_sets(&self) -> (BTreeSet<crate::ids::ReturnId>, BTreeSet<TrackId>) {
        (
            self.mixer.returns.iter().map(|r| r.id).collect(),
            self.tracks.iter().map(|t| t.id).collect(),
        )
    }

    /// Position, limit, id, slot and instrument checks for a track about to be added.
    fn check_track_placement(&self, index: usize, track: &Track) -> Result<(), EditError> {
        if index > self.tracks.len() {
            return Err(EditError::Invalid(format!(
                "track index {index} is past the end ({} tracks)",
                self.tracks.len()
            )));
        }
        if self.tracks.len() >= MAX_TRACKS {
            return Err(EditError::Invalid(format!(
                "at most {MAX_TRACKS} tracks are supported"
            )));
        }
        if self.tracks.iter().any(|t| t.id == track.id) {
            return Err(EditError::Duplicate(format!("track {}", track.id.0)));
        }
        if usize::from(track.slot.0) >= MAX_TRACKS {
            return Err(EditError::Invalid(format!(
                "slot {} is out of range",
                track.slot.0
            )));
        }
        if self.tracks.iter().any(|t| t.slot == track.slot) {
            return Err(EditError::Duplicate(format!("slot {}", track.slot.0)));
        }
        self.check_instrument(track.instrument)
    }

    fn add_track(&mut self, index: usize, mut track: Track) -> Applied {
        self.check_track_placement(index, &track)?;

        clamp_strip(&mut track.strip);
        normalize_track_lanes(&mut track.automation);
        track.clips.iter_mut().for_each(clamp_clip);
        track.clips.sort_by_key(|c| c.start);
        let mut problems = Vec::new();
        for c in &track.clips {
            if self.pattern_index(c.pattern).is_err() {
                problems.push(format!(
                    "clip at tick {} names missing pattern {}",
                    c.start, c.pattern.0
                ));
            }
        }
        check_overlaps(&track.name, &track.clips, &mut problems);
        let (returns, mut tracks) = self.mixer_sets();
        tracks.insert(track.id);
        let owner = format!("track \"{}\"", track.name);
        check_strip_refs(&owner, &track.strip, &returns, &tracks, &mut problems);
        check_strip_limits(&owner, &track.strip, &mut problems);
        let lanes = (&track.automation, track.strip.inserts.as_slice());
        check_track_lanes(&owner, lanes, &mut problems);
        problems_to_result(problems)?;
        let mut seen = BTreeSet::new();
        for c in &track.clips {
            if !seen.insert(c.id) || self.clip_id_taken(c.id) {
                return Err(EditError::Duplicate(format!("clip id {}", c.id.0)));
            }
        }

        let id = track.id;
        let max_clip = track.clips.iter().map(|c| c.id.0).max();
        let lane_returns: Vec<ReturnId> = track.lane_returns().collect();
        self.tracks.insert(index, track);
        self.bump_id(id.0);
        lane_returns.into_iter().for_each(|r| self.bump_id(r.0));
        if let Some(m) = max_clip {
            self.bump_session_id(m);
        }
        let mut dirty = track_dirty(id);
        dirty.track_list = true;
        if let Some(snap) = self.strip_snapshot(StripId::Track(id)) {
            dirty.merge(Dirty::op(MixerOp::TrackAdded(Box::new(snap))));
        }
        Ok((Edit::RemoveTrack { id }, dirty))
    }

    fn remove_track(&mut self, id: TrackId) -> Applied {
        let ti = self.track_index(id)?;
        let key_user = self
            .tracks
            .iter()
            .filter(|t| t.id != id)
            .map(|t| (format!("track \"{}\"", t.name), &t.strip.inserts))
            .chain(
                self.mixer
                    .returns
                    .iter()
                    .map(|r| (format!("return \"{}\"", r.name), &r.strip.inserts)),
            )
            .chain(std::iter::once((
                "master".to_string(),
                &self.mixer.master.inserts,
            )))
            .find(|(_, inserts)| {
                inserts
                    .iter()
                    .any(|i| i.sidechain.is_some_and(|s| s.track == id))
            });
        if let Some((owner, _)) = key_user {
            return Err(EditError::InUse(format!(
                "track {id} is the sidechain source of {owner}",
                id = id.0
            )));
        }
        let track = self.tracks.remove(ti);
        let mut dirty = track_dirty(id);
        dirty.track_list = true;
        dirty.merge(Dirty::op(MixerOp::TrackRemoved { slot: track.slot }));
        Ok((Edit::AddTrack { index: ti, track }, dirty))
    }

    fn move_track(&mut self, from: usize, to: usize) -> Applied {
        let n = self.tracks.len();
        if from >= n || to >= n {
            return Err(EditError::Invalid(format!(
                "cannot move track {from} to {to} with {n} tracks"
            )));
        }
        let track = self.tracks.remove(from);
        self.tracks.insert(to, track);
        let dirty = Dirty {
            track_list: from != to,
            ..Dirty::default()
        };
        Ok((Edit::MoveTrack { from: to, to: from }, dirty))
    }

    fn set_strip(&mut self, track: TrackId, mut strip: StripModel) -> Applied {
        let ti = self.track_index(track)?;
        clamp_strip(&mut strip);
        let (returns, tracks) = self.mixer_sets();
        let mut problems = Vec::new();
        let owner = format!("track \"{}\"", self.tracks[ti].name);
        check_strip_refs(&owner, &strip, &returns, &tracks, &mut problems);
        check_strip_limits(&owner, &strip, &mut problems);
        let lanes = (&self.tracks[ti].automation, strip.inserts.as_slice());
        check_track_lanes(&owner, lanes, &mut problems);
        problems_to_result(problems)?;
        let old = std::mem::replace(&mut self.tracks[ti].strip, strip);
        let mut dirty = Dirty {
            mixer: true,
            ..Dirty::default()
        };
        if let Some(snap) = self.strip_snapshot(StripId::Track(track)) {
            dirty.merge(Dirty::op(MixerOp::ResyncStrip(Box::new(snap))));
        }
        Ok((Edit::SetStrip { track, strip: old }, dirty))
    }

    // ---- patches ----

    fn add_patch(&mut self, mut patch: PatchSpec) -> Applied {
        patch.clamp_params();
        if self.patches.iter().any(|p| p.id == patch.id) {
            return Err(EditError::Duplicate(format!("patch {}", patch.id.0)));
        }
        let id = patch.id;
        let at = self.patches.partition_point(|p| p.id < id);
        self.patches.insert(at, patch);
        self.bump_id(id.0);
        Ok((Edit::RemovePatch { id }, patch_dirty(id)))
    }

    fn remove_patch(&mut self, id: PatchId) -> Applied {
        let pi = self.patch_index(id)?;
        self.check_patch_unused(id)?;
        let patch = self.patches.remove(pi);
        Ok((Edit::AddPatch { patch }, patch_dirty(id)))
    }

    fn set_patch(&mut self, mut patch: PatchSpec) -> Applied {
        patch.clamp_params();
        let pi = self.patch_index(patch.id)?;
        let id = patch.id;
        let old = std::mem::replace(&mut self.patches[pi], patch);
        let mut dirty = patch_dirty(id);
        // A lane of an oscillator that comes or goes starts or stops driving, and
        // so does one that acts on a synth sound but not on a cymbal.
        let new = &self.patches[pi];
        if old.oscs.len() != new.oscs.len() || old.model != new.model {
            dirty.tracks.extend(self.tracks_with_lanes());
        }
        Ok((Edit::SetPatch { patch: old }, dirty))
    }

    // ---- timing, loop, mixer ----

    fn set_tempo(&mut self, mut tempo: Vec<TempoPoint>) -> Applied {
        for p in &mut tempo {
            p.bpm = clamp_bpm(p.bpm);
        }
        let mut problems = Vec::new();
        check_tempo(&tempo, &mut problems);
        problems_to_result(problems)?;
        let old = std::mem::replace(&mut self.timing.tempo, tempo);
        Ok((Edit::SetTempo { tempo: old }, all_tracks()))
    }

    fn set_time_signature(&mut self, sig: (u8, u8)) -> Applied {
        if !time_signature_ok(sig) {
            return Err(EditError::Invalid(format!(
                "time signature {}/{} is not valid",
                sig.0, sig.1
            )));
        }
        let old = std::mem::replace(&mut self.timing.time_signature, sig);
        Ok((Edit::SetTimeSignature { sig: old }, all_tracks()))
    }

    fn set_loop(&mut self, mut region: Option<LoopRegion>) -> Applied {
        if let Some(r) = &mut region {
            r.start = r.start.clamp(0, MAX_TICK);
            r.end = r.end.clamp(0, MAX_TICK);
        }
        let mut problems = Vec::new();
        check_loop(region.as_ref(), &mut problems);
        problems_to_result(problems)?;
        let old = std::mem::replace(&mut self.loop_region, region);
        let dirty = Dirty {
            loop_region: true,
            ..Dirty::default()
        };
        Ok((Edit::SetLoop { region: old }, dirty))
    }

    /// Sidechain and send references of every strip against the new mixer's returns.
    fn check_mixer_refs(
        &self,
        mixer: &MixerModel,
        returns: &BTreeSet<crate::ids::ReturnId>,
        problems: &mut Vec<String>,
    ) {
        let tracks: BTreeSet<TrackId> = self.tracks.iter().map(|t| t.id).collect();
        for t in &self.tracks {
            check_strip_refs(
                &format!("track \"{}\"", t.name),
                &t.strip,
                returns,
                &tracks,
                problems,
            );
        }
        for r in &mixer.returns {
            check_strip_refs(
                &format!("return \"{}\"", r.name),
                &r.strip,
                returns,
                &tracks,
                problems,
            );
        }
        for (patch, strip) in &self.channels {
            let owner = format!("channel of patch {}", patch.0);
            check_strip_refs(&owner, strip, returns, &tracks, problems);
        }
        crate::validate::check_inserts_refs("master", &mixer.master.inserts, &tracks, problems);
    }

    fn set_mixer(&mut self, mut mixer: MixerModel) -> Applied {
        mixer
            .returns
            .iter_mut()
            .for_each(|r| clamp_return_strip(&mut r.strip));
        clamp_master(&mut mixer.master);
        let mut problems = Vec::new();
        check_return_rules(&mixer.returns, &mut problems);
        check_insert_count("master", &mixer.master.inserts, &mut problems);
        check_no_lanes("master", &mixer.master.inserts, &mut problems);
        for r in &mixer.returns {
            check_strip_limits(&format!("return \"{}\"", r.name), &r.strip, &mut problems);
        }
        let mut seen = BTreeSet::new();
        for r in &mixer.returns {
            if !seen.insert(r.id) {
                problems.push(format!("duplicate return id {} (\"{}\")", r.id.0, r.name));
            }
        }
        self.check_mixer_refs(&mixer, &seen, &mut problems);
        problems_to_result(problems)?;
        if !return_slots_usable(&mixer.returns) {
            assign_return_slots(&mut mixer.returns, &self.mixer.returns);
        }
        let max_return = mixer.returns.iter().map(|r| r.id.0).max();
        let old = std::mem::replace(&mut self.mixer, mixer);
        if let Err(e) = build_routing(self) {
            self.mixer = old;
            return Err(EditError::Invalid(e.to_string()));
        }
        if let Some(m) = max_return {
            self.bump_id(m);
        }
        let dirty = Dirty::op(MixerOp::ResyncMixer(Box::new(self.mixer_snapshot())));
        Ok((Edit::SetMixer { mixer: old }, dirty))
    }
}

fn patch_dirty(id: PatchId) -> Dirty {
    Dirty {
        patches: BTreeSet::from([id]),
        ..Dirty::default()
    }
}

fn all_tracks() -> Dirty {
    Dirty {
        all_tracks: true,
        ..Dirty::default()
    }
}
