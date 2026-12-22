//! Clip operations of the Arrangement screen (PLAN.md 6.4, 6.5). Every
//! operation is a `SetClip`, `AddClip`, `RemoveClip` or a `Group` of them, so
//! one undo step reverts it and the engine only ever gets a new score.

use project::dirty::StripFlag;
use project::edit::Edit;
use project::ids::{ClipId, TrackId};
use project::model::{Clip, Track};
use project::timing::{Tick, snap_floor};
use project::validate::find_pattern;

use crate::action::Action;
use crate::app::App;
use crate::coalesce::{clip_len_key, clip_move_key};
use crate::track_ops::Placement;
use crate::view::Screen;

/// A clip and the track it is on.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub track: TrackId,
    pub clip: Clip,
}

/// Whether `clip` would overlap another clip of `track` (touching is fine).
fn overlaps_other(track: &Track, clip: &Clip) -> bool {
    let end = clip.start.saturating_add(clip.length);
    track
        .clips
        .iter()
        .filter(|c| c.id != clip.id)
        .any(|c| c.start < end && clip.start < c.start.saturating_add(c.length))
}

/// The last snap-grid tick inside `clip`.
fn last_snap_in(clip: &Clip, snap: Tick) -> Tick {
    snap_floor(clip.start + clip.length - 1, snap)
}

impl App {
    /// Carries out the clip actions of the Arrangement screen.
    pub(crate) fn dispatch_clip(&mut self, action: Action) {
        let snap = self.ui.arr.snap_ticks(self.project.timing.time_signature);
        match action {
            Action::ClipNew => self.clip_new(),
            Action::ClipNewPattern => self.new_pattern(None),
            Action::ClipOpen => self.clip_open(),
            Action::ClipDelete => self.clip_delete(),
            Action::ClipDuplicate => self.clip_duplicate(),
            Action::ClipSetPattern => self.clip_set_pattern(),
            Action::ClipSplit => self.clip_split(),
            Action::ClipMoveLeft => self.clip_move(-snap),
            Action::ClipMoveRight => self.clip_move(snap),
            Action::ClipMoveTrackUp => self.clip_to_track(-1),
            Action::ClipMoveTrackDown => self.clip_to_track(1),
            Action::ClipLonger => self.clip_resize(snap),
            Action::ClipShorter => self.clip_resize(-snap),
            Action::ClipMute => self.clip_mute(),
            Action::TrackNew => self.new_track(),
            Action::TrackMute => self.arr_track_flag(StripFlag::Mute),
            Action::TrackSolo => self.arr_track_flag(StripFlag::Solo),
            Action::LoopStartHere => self.loop_start_here(),
            Action::LoopEndHere => self.loop_end_here(),
            Action::SeekToCursor => self.seek_to_cursor(),
            _ => {}
        }
    }

    /// The track a new clip goes on: the arrangement row on the Arrangement
    /// screen, else the edited track.
    pub(crate) fn placement_track(&self) -> Option<TrackId> {
        if self.ui.screen == Screen::Arrangement {
            return self.project.tracks.get(self.ui.arr.row).map(|t| t.id);
        }
        self.edited_track().map(|t| t.id)
    }

    /// The clip under the arrangement cursor with its track.
    fn cursor_target(&self) -> Option<Target> {
        let clip = self.clip_under_arr_cursor()?.clone();
        let track = self.project.tracks.get(self.ui.arr.row)?.id;
        Some(Target { track, clip })
    }

    /// [`Self::cursor_target`], or a status line saying there is none.
    fn require_target(&mut self) -> Option<Target> {
        let target = self.cursor_target();
        if target.is_none() {
            self.set_status("No clip under the cursor");
        }
        target
    }

    /// Whether the clip fits its track; else says so in the status line.
    fn fits(&mut self, target: &Target) -> bool {
        let overlap = self
            .project
            .tracks
            .iter()
            .find(|t| t.id == target.track)
            .is_some_and(|t| overlaps_other(t, &target.clip));
        if overlap {
            self.set_status("Clip overlaps another");
        }
        !overlap
    }

    /// Adds the clip unless it would overlap another.
    fn add_clip(&mut self, label: &str, target: &Target) -> bool {
        let Target { track, clip } = target.clone();
        self.fits(target) && self.edit(label, Edit::AddClip { track, clip }, None)
    }

    /// Replaces the clip of the same id unless the result would overlap another.
    fn set_clip(&mut self, label: &str, target: &Target, key: Option<u64>) -> bool {
        let Target { track, clip } = target.clone();
        self.fits(target) && self.edit(label, Edit::SetClip { track, clip }, key)
    }

    // ---- new, open, delete, duplicate ------------------------------------

    /// `n`: a clip of the current pattern at the cursor, as long as the
    /// pattern or the gap before the next clip.
    fn clip_new(&mut self) {
        let Some((pattern, length)) = self.edited_pattern().map(|p| (p.id, p.length)) else {
            self.set_status("This song has no pattern");
            return;
        };
        let Some(track) = self.placement_track() else {
            self.set_status("No track to place a clip on");
            return;
        };
        let start = self.ui.arr.cursor_tick;
        let place = Placement {
            track,
            pattern,
            pattern_length: length,
            start,
        };
        let clip = match self.place_clip(place) {
            Ok(clip) => clip,
            Err(message) => return self.set_status(message),
        };
        let start = clip.start;
        if self.add_clip("New clip", &Target { track, clip }) {
            self.arr_cursor_to(start);
        }
    }

    /// `i`: opens the clip under the cursor in the Pattern screen, the pattern
    /// cursor on the pattern tick the arrangement cursor plays.
    fn clip_open(&mut self) {
        let Some(Target { track, clip }) = self.require_target() else {
            return;
        };
        let Some(length) = find_pattern(&self.project, clip.pattern).map(|p| p.length.max(1))
        else {
            self.set_status("The clip's pattern is missing");
            return;
        };
        let local = (self.ui.arr.cursor_tick - clip.start + clip.offset).rem_euclid(length);
        self.leave_visual();
        self.ui.pattern = Some(clip.pattern);
        self.ui.track = Some(track);
        self.reset_cursor();
        let snap = self.ui.roll.snap_ticks();
        self.ui.roll.cursor_tick = project::timing::snap_floor(local, snap);
        self.ui.screen = Screen::Pattern;
        self.revalidate_ui();
    }

    fn clip_delete(&mut self) {
        let Some(Target { track, clip }) = self.require_target() else {
            return;
        };
        self.edit("Delete clip", Edit::RemoveClip { track, id: clip.id }, None);
    }

    /// `d`: a copy right after the clip, the cursor on it.
    fn clip_duplicate(&mut self) {
        let Some(Target { track, clip }) = self.require_target() else {
            return;
        };
        let copy = Clip {
            id: ClipId(self.project.alloc_session_id()),
            start: clip.start.saturating_add(clip.length),
            ..clip
        };
        let start = copy.start;
        if self.add_clip("Duplicate clip", &Target { track, clip: copy }) {
            self.arr_cursor_to(start);
        }
    }

    /// `c`: the clip under the cursor plays the current pattern.
    fn clip_set_pattern(&mut self) {
        let Some(pattern) = self.ui.pattern else {
            self.set_status("This song has no pattern");
            return;
        };
        let Some(mut target) = self.require_target() else {
            return;
        };
        if target.clip.pattern == pattern {
            self.set_status("The clip already plays this pattern");
            return;
        }
        target.clip.pattern = pattern;
        self.set_clip("Set clip pattern", &target, None);
    }

    // ---- split, move, resize, mute ---------------------------------------

    /// `S`: cuts the clip at the cursor into two. A note that spans the cut is
    /// cut too (compile truncates it at the clip end): the status says how many.
    fn clip_split(&mut self) {
        let Some(Target { track, clip }) = self.require_target() else {
            return;
        };
        let cursor = self.ui.arr.cursor_tick;
        let Some(pattern) = find_pattern(&self.project, clip.pattern) else {
            self.set_status("The clip's pattern is missing");
            return;
        };
        if cursor <= clip.start {
            self.set_status("Split: the cursor is at the clip's start");
            return;
        }
        let cut = cursor - clip.start;
        let offset = (clip.offset + cut).rem_euclid(pattern.length.max(1));
        let crossing = pattern
            .notes
            .iter()
            .filter(|n| (0..pattern.length).contains(&n.start))
            .filter(|n| n.start < offset && n.start + n.length > offset)
            .count();
        let right = Clip {
            id: ClipId(self.project.alloc_session_id()),
            start: cursor,
            length: clip.length - cut,
            offset,
            ..clip.clone()
        };
        let left = Clip {
            length: cut,
            ..clip
        };
        let edits = vec![
            Edit::SetClip { track, clip: left },
            Edit::AddClip { track, clip: right },
        ];
        if self.edit("Split clip", Edit::Group(edits), None) && crossing > 0 {
            self.set_status(format!("Split cut {crossing} notes"));
        }
    }

    /// `<` `>`: moves the clip by `dt` ticks and the cursor with it, so the
    /// next press moves the same clip.
    fn clip_move(&mut self, dt: Tick) {
        let Some(mut target) = self.require_target() else {
            return;
        };
        if target.clip.start + dt < 0 {
            self.set_status("Clip is at the song start");
            return;
        }
        let key = Some(clip_move_key(target.clip.id));
        target.clip.start += dt;
        if self.set_clip("Move clip", &target, key) {
            self.arr_cursor_to(self.ui.arr.cursor_tick + dt);
        }
    }

    /// `+` `-`: the clip longer or shorter by `dt` ticks (one snap), at least one snap.
    fn clip_resize(&mut self, dt: Tick) {
        let Some(mut target) = self.require_target() else {
            return;
        };
        let snap = self.ui.arr.snap_ticks(self.project.timing.time_signature);
        let length = target.clip.length + dt;
        if length < snap {
            self.set_status("Clip is already as short as a snap");
            return;
        }
        let key = Some(clip_len_key(target.clip.id));
        target.clip.length = length;
        let (start, snap_floor_end) = (target.clip.start, last_snap_in(&target.clip, snap));
        if self.set_clip("Resize clip", &target, key) && dt < 0 {
            // Keep the cursor on the clip so the next press finds it again.
            let cursor = self.ui.arr.cursor_tick.min(snap_floor_end.max(start));
            self.arr_cursor_to(cursor);
        }
    }

    fn clip_mute(&mut self) {
        let Some(mut target) = self.require_target() else {
            return;
        };
        target.clip.muted = !target.clip.muted;
        let (label, status) = if target.clip.muted {
            ("Mute clip", "Clip muted")
        } else {
            ("Unmute clip", "Clip unmuted")
        };
        if self.set_clip(label, &target, None) {
            self.set_status(status);
        }
    }

    /// `J` `K`: moves the clip to the next track below (`+1`) or above (`-1`);
    /// the row and the edited track follow it. All or nothing.
    fn clip_to_track(&mut self, delta: isize) {
        let Some(Target { track, clip }) = self.require_target() else {
            return;
        };
        let row = self.ui.arr.row.checked_add_signed(delta);
        let Some((row, dest)) = row.and_then(|r| Some((r, self.project.tracks.get(r)?.clone())))
        else {
            self.set_status("No track there");
            return;
        };
        if overlaps_other(&dest, &clip) {
            self.set_status("Clip overlaps another");
            return;
        }
        let edits = vec![
            Edit::RemoveClip { track, id: clip.id },
            Edit::AddClip {
                track: dest.id,
                clip,
            },
        ];
        if self.edit("Move clip to track", Edit::Group(edits), None) {
            self.ui.arr.row = row;
            self.ui.track = Some(dest.id);
            self.ensure_arr_visible();
        }
    }

    /// Puts the arrangement cursor on `tick` and scrolls to it.
    fn arr_cursor_to(&mut self, tick: Tick) {
        self.ui.arr.cursor_tick = tick;
        self.ensure_arr_visible();
    }

    // ---- absolute setters of the pointer gestures -------------------------

    /// The track index and a copy of the clip `id`.
    fn clip_with_row(&self, id: ClipId) -> Option<(usize, Clip)> {
        self.project.tracks.iter().enumerate().find_map(|(row, t)| {
            let clip = t.clips.iter().find(|c| c.id == id)?;
            Some((row, clip.clone()))
        })
    }

    /// Moves the clip to start at `start` on track `row`. Nothing changes
    /// (and `false` comes back) when it would overlap a clip there; `true`
    /// when the clip is at the target afterwards. The gesture of a drag
    /// merges the steps, so no coalescing key.
    pub(crate) fn clip_move_to(&mut self, id: ClipId, row: usize, start: Tick) -> bool {
        let Some((from, clip)) = self.clip_with_row(id) else {
            return false;
        };
        if from == row && clip.start == start {
            return true;
        }
        let Some(dest) = self.project.tracks.get(row) else {
            return false;
        };
        let moved = Clip { start, ..clip };
        if overlaps_other(dest, &moved) {
            return false;
        }
        let dest = dest.id;
        if from == row {
            let edit = Edit::SetClip {
                track: dest,
                clip: moved,
            };
            return self.edit("Move clip", edit, None);
        }
        let track = self.project.tracks[from].id;
        let edits = vec![
            Edit::RemoveClip { track, id },
            Edit::AddClip {
                track: dest,
                clip: moved,
            },
        ];
        self.edit("Move clip to track", Edit::Group(edits), None)
    }

    /// Gives the clip the length `length` (its start stays). No change when
    /// it is that long already or would overlap the next clip.
    pub(crate) fn clip_resize_to(&mut self, id: ClipId, length: Tick) -> bool {
        let Some((row, clip)) = self.clip_with_row(id) else {
            return false;
        };
        let track = &self.project.tracks[row];
        let resized = Clip { length, ..clip };
        if track.clips.iter().any(|c| c.id == id && c.length == length) {
            return true;
        }
        if overlaps_other(track, &resized) {
            return false;
        }
        let edit = Edit::SetClip {
            track: track.id,
            clip: resized,
        };
        self.edit("Resize clip", edit, None)
    }
}
