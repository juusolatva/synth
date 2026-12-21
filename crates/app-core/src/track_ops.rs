//! Track, pattern and clip placement commands (PLAN.md 6.4, 7.1). Every
//! operation is an existing `Edit`, or a `Group` of them, so one undo step
//! reverts it and the engine translation needs nothing new.

use project::edit::Edit;
use project::ids::{ClipId, MAX_TRACKS, NoteId, PatchId, PatternId, TrackId};
use project::model::{Clip, InstrumentRef, Pattern, Project, Track};
use project::patch::PatchSpec;
use project::timing::{Tick, snap_floor};

use crate::app::App;
use crate::command_line::MAX_PATTERN_BARS;
use crate::song::{DEFAULT_PATTERN_BARS, INIT_PATCH_NAME};

/// Palette entries a new track's colour cycles through.
const TRACK_COLORS: usize = 8;

/// Where a clip of `pattern` goes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Placement {
    pub track: TrackId,
    pub pattern: PatternId,
    /// Length of the pattern, the clip's length before it is cut to the gap.
    pub pattern_length: Tick,
    /// Floored to the arrangement snap by [`App::place_clip`].
    pub start: Tick,
}

/// The edit that deletes track `id` and how many sidechain keys it clears:
/// a track that keys other inserts cannot be removed alone, so those keys
/// are cleared in the same undo step (`Project::sidechain_users`). Undo
/// restores the track and every key.
pub(crate) fn delete_track_edit(project: &Project, id: TrackId) -> (Edit, usize) {
    let users = project.sidechain_users(id);
    if users.is_empty() {
        return (Edit::RemoveTrack { id }, 0);
    }
    let cleared = users.len();
    let mut edits: Vec<Edit> = users
        .into_iter()
        .map(|(target, index)| Edit::SetInsertSidechain {
            target,
            index,
            sidechain: None,
        })
        .collect();
    edits.push(Edit::RemoveTrack { id });
    (Edit::Group(edits), cleared)
}

/// Free ticks from `start` to the next clip of `track`; 0 while `start` is
/// inside a clip.
fn gap_after(track: &Track, start: Tick) -> Tick {
    let inside = track
        .clips
        .iter()
        .any(|c| c.start <= start && start < c.start.saturating_add(c.length));
    if inside {
        return 0;
    }
    let next = track.clips.iter().map(|c| c.start).filter(|s| *s > start);
    next.min().map_or(Tick::MAX, |s| s - start)
}

/// The first "{prefix} N" that `used` does not contain, counting from 1.
fn first_unused_name<'a>(prefix: &str, used: impl Iterator<Item = &'a str>) -> String {
    let used: Vec<&str> = used.collect();
    (1..)
        .map(|n| format!("{prefix} {n}"))
        .find(|name| !used.contains(&name.as_str()))
        .unwrap_or_default()
}

impl App {
    /// The clip a placement makes: at the snapped start, as long as the
    /// pattern but cut to the gap before the next clip. `Err` carries the
    /// status text when less than one arrangement snap is free.
    pub(crate) fn place_clip(&mut self, at: Placement) -> Result<Clip, String> {
        let snap = self.ui.arr.snap_ticks(self.project.timing.time_signature);
        let start = snap_floor(at.start, snap).max(0);
        let track = self.project.tracks.iter().find(|t| t.id == at.track);
        let Some(track) = track else {
            return Err("No track to place a clip on".to_owned());
        };
        let gap = gap_after(track, start);
        if gap < snap {
            return Err("No room for a clip here".to_owned());
        }
        let length = at.pattern_length.min(gap);
        let id = ClipId(self.project.alloc_session_id());
        Ok(Clip {
            id,
            pattern: at.pattern,
            start,
            length,
            ..Clip::default()
        })
    }

    /// `:track`: a track with its own copy of the Init patch, in the lowest
    /// free slot, at the end of the list, and selected.
    pub(crate) fn new_track(&mut self) {
        let Some(slot) = self.project.free_slot() else {
            self.set_status(format!("No free track slot ({MAX_TRACKS} max)"));
            return;
        };
        let index = self.project.tracks.len();
        let name = first_unused_name("Track", self.project.tracks.iter().map(|t| t.name.as_str()));
        let patch = PatchSpec {
            id: PatchId(self.project.alloc_id()),
            name: INIT_PATCH_NAME.to_owned(),
            ..PatchSpec::default()
        };
        let track = Track {
            id: TrackId(self.project.alloc_id()),
            name,
            color: u8::try_from(index % TRACK_COLORS).unwrap_or(0),
            instrument: InstrumentRef::Synth(patch.id),
            slot,
            ..Track::default()
        };
        let id = track.id;
        let edits = vec![Edit::AddPatch { patch }, Edit::AddTrack { index, track }];
        if self.edit("New track", Edit::Group(edits), None) {
            self.ui.track = Some(id);
            self.ui.arr.row = index;
            self.revalidate_ui();
        }
    }

    /// `:newpat [BARS]`: a new empty pattern ("Pattern N", the current
    /// pattern's length in bars, else 4) and a clip of it on the edited track
    /// at the arrangement cursor, in one undo step. The pattern becomes the
    /// edited one.
    pub(crate) fn new_pattern(&mut self, bars: Option<u32>) {
        let Some(track) = self.placement_track() else {
            self.set_status("There is no track to place a clip on");
            return;
        };
        let length = self.bar_ticks() * i64::from(bars.unwrap_or_else(|| self.default_new_bars()));
        let used = self.project.patterns.iter().map(|p| p.name.as_str());
        let name = first_unused_name("Pattern", used);
        let pattern = Pattern {
            id: PatternId(self.project.alloc_id()),
            name,
            length,
            ..Pattern::default()
        };
        let place = Placement {
            track,
            pattern: pattern.id,
            pattern_length: length,
            start: self.ui.arr.cursor_tick,
        };
        let clip = match self.place_clip(place) {
            Ok(clip) => clip,
            Err(message) => return self.set_status(message),
        };
        let id = pattern.id;
        let start = clip.start;
        let edits = vec![Edit::AddPattern { pattern }, Edit::AddClip { track, clip }];
        if self.edit("New pattern", Edit::Group(edits), None) {
            self.select_new_pattern(id, track);
            self.ui.arr.cursor_tick = start;
        }
    }

    /// Bars of a new pattern: those of the edited pattern, else the default.
    fn default_new_bars(&self) -> u32 {
        let bar = self.bar_ticks().max(1);
        let bars = self.edited_pattern().map(|p| (p.length / bar).max(1));
        let bars = bars.unwrap_or(DEFAULT_PATTERN_BARS);
        u32::try_from(bars).unwrap_or(1).min(MAX_PATTERN_BARS)
    }

    /// Makes `pattern` the edited pattern on `track`, cursor at its start.
    fn select_new_pattern(&mut self, pattern: PatternId, track: TrackId) {
        self.leave_visual();
        self.ui.pattern = Some(pattern);
        self.ui.track = Some(track);
        self.ui.roll.cursor_tick = 0;
        self.ui.roll.scroll_tick = 0;
        self.revalidate_ui();
    }

    /// `:clone`: a copy of the edited pattern, notes with fresh ids, selected.
    pub(crate) fn clone_pattern(&mut self) {
        let Some(source) = self.edited_pattern().cloned() else {
            self.set_status("This song has no pattern");
            return;
        };
        let used = self.project.patterns.iter().map(|p| p.name.as_str());
        let name = first_unused_name("Pattern", used);
        let id = PatternId(self.project.alloc_id());
        let notes = source
            .notes
            .into_iter()
            .map(|n| project::model::Note {
                id: NoteId(self.project.alloc_session_id()),
                ..n
            })
            .collect();
        let pattern = Pattern {
            id,
            name,
            notes,
            ..source
        };
        if self.edit("Clone pattern", Edit::AddPattern { pattern }, None) {
            self.leave_visual();
            self.ui.pattern = Some(id);
            self.revalidate_ui();
        }
    }

    /// `:deltrack`: removes the target track (the highlighted row on the
    /// Arrangement screen, else the edited track; never the last one) with its clips.
    pub(crate) fn delete_track(&mut self) {
        if self.project.tracks.len() <= 1 {
            self.set_status("Cannot delete the last track");
            return;
        }
        let Some(id) = self.placement_track() else {
            return;
        };
        let (edit, cleared) = delete_track_edit(&self.project, id);
        if self.edit("Delete track", edit, None) {
            self.ui.track = None;
            self.revalidate_ui();
            if cleared > 0 {
                let s = if cleared == 1 { "" } else { "s" };
                self.set_status(format!("Track deleted, {cleared} sidechain key{s} cleared"));
            }
        }
    }

    /// `:name TEXT`: renames the edited pattern.
    pub(crate) fn rename_pattern(&mut self, name: &str) {
        let edit = self.edited_pattern().map(|p| Edit::SetPatternProps {
            id: p.id,
            name: name.to_owned(),
            length: p.length,
            swing: p.swing,
        });
        self.rename("Rename pattern", edit);
    }

    /// `:trackname TEXT`: renames the target track (see `delete_track`).
    pub(crate) fn rename_track(&mut self, name: &str) {
        let target = self.placement_track();
        let track = target.and_then(|id| self.project.tracks.iter().find(|t| t.id == id));
        let edit = track.map(|t| Edit::SetTrackProps {
            name: name.to_owned(),
            id: t.id,
            color: t.color,
            instrument: t.instrument,
            armed: t.armed,
        });
        self.rename("Rename track", edit);
    }

    /// Applies a rename, or says there is nothing to rename.
    fn rename(&mut self, label: &str, edit: Option<Edit>) {
        match edit {
            Some(edit) => {
                self.edit(label, edit, None);
            }
            None => self.set_status(format!("{label}: nothing to rename")),
        }
    }
}
