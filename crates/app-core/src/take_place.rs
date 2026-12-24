//! Recording, second half: the edits that put one note of a take into the
//! project: into the clip under it, or into a new pattern and clip. A new
//! note wins over an older one of its pitch.

use std::ops::Range;

use project::compile::{swing_shift, unswing};
use project::edit::Edit;
use project::ids::{ClipId, NoteId, PatternId, TrackId};
use project::model::{Clip, InstrumentRef, KitSpec, Note, Pattern, Project, Track};
use project::timing::{Tick, bar_len_ticks, snap_floor, snap_nearest};
use project::validate::{MAX_TICK, find_pattern};

use crate::command_line::MAX_PATTERN_BARS;
use crate::names::first_unused_name;
use crate::take::{MIN_LENGTH, TakeNote, TakeRules};

/// Where a take's notes go.
#[derive(Debug)]
pub(crate) struct Placer {
    pub track: TrackId,
    pub loop_region: Option<(Tick, Tick)>,
    /// The grid starts are snapped to, if the take quantizes.
    pub snap: Option<Tick>,
    /// Notes dropped because the drum kit has no pad for them.
    pub outside_kit: u32,
    /// Clips the take made, which it may extend.
    own_clips: Vec<ClipId>,
}

/// The pattern a note goes into and where in it.
struct Spot<'a> {
    pattern: &'a Pattern,
    /// The pattern's length once `edits` are applied.
    length: Tick,
    local: Tick,
    /// Ticks left until the clip ends.
    room: Tick,
    /// Extends the clip first.
    edits: Vec<Edit>,
}

fn end_of(clip: &Clip) -> Tick {
    clip.start.saturating_add(clip.length)
}

fn clip_at(track: &Track, tick: Tick) -> Option<&Clip> {
    track
        .clips
        .iter()
        .find(|c| (c.start..end_of(c)).contains(&tick))
}

/// The pattern position `clip` plays at `tick`.
fn local_of(clip: &Clip, length: Tick, tick: Tick) -> Tick {
    (tick - clip.start + clip.offset).rem_euclid(length.max(1))
}

/// The end of the last clip before `tick` and the start of the first after it.
fn gap_around(track: &Track, tick: Tick) -> (Tick, Tick) {
    let before = track.clips.iter().map(end_of).filter(|&end| end <= tick);
    let after = track.clips.iter().map(|c| c.start).filter(|&s| s > tick);
    (before.max().unwrap_or(0), after.min().unwrap_or(MAX_TICK))
}

/// Whether `clip` is the only one that plays `pattern`, all of it once.
fn plays_alone(project: &Project, clip: &Clip, pattern: &Pattern) -> bool {
    let users = project
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| c.pattern == pattern.id);
    clip.offset == 0 && clip.length == pattern.length && users.count() == 1
}

/// The edits that add `note` to the pattern of `spot`, cut at the ends of the
/// pattern and the clip. Of the notes of its pitch, one at its start gives
/// way, one reaching in is cut back and a later one ends the new note.
fn note_edits(spot: Spot, mut note: Note) -> Vec<Edit> {
    let id = spot.pattern.id;
    note.start = spot.local.min(spot.length - MIN_LENGTH).max(0);
    let room = spot.room.min(spot.length - note.start);
    note.length = note.length.min(room).max(1);
    let mut edits = spot.edits;
    let same_pitch = spot
        .pattern
        .notes
        .iter()
        .filter(|n| n.pitch == note.pitch && n.start < spot.length);
    for old in same_pitch {
        if old.start == note.start {
            edits.push(Edit::RemoveNote {
                pattern: id,
                id: old.id,
            });
        } else if old.start > note.start {
            note.length = note.length.min(old.start - note.start);
        } else if old.start + old.length > note.start {
            let cut = Note {
                length: note.start - old.start,
                ..old.clone()
            };
            edits.push(Edit::SetNote {
                pattern: id,
                note: cut,
            });
        }
    }
    edits.push(Edit::AddNote { pattern: id, note });
    edits
}

impl Placer {
    pub fn new(track: TrackId) -> Self {
        Self {
            track,
            loop_region: None,
            snap: None,
            outside_kit: 0,
            own_clips: Vec::new(),
        }
    }

    /// Takes over the loop and the snap the take measures by now.
    pub fn follow(&mut self, rules: &TakeRules) {
        self.loop_region = rules.loop_region;
        self.snap = rules.quantize.then_some(rules.snap);
    }

    /// The edits that add `note`, to be applied before the next note is
    /// placed. They are empty for a note without a pad. `None` if the track is
    /// gone.
    pub fn place(&mut self, project: &mut Project, note: &TakeNote) -> Option<Vec<Edit>> {
        let track = project.tracks.iter().find(|t| t.id == self.track)?;
        if let InstrumentRef::DrumKit(kit) = track.instrument {
            let has_pad = |k: &KitSpec| k.pads.iter().any(|p| p.note == note.pitch);
            if !project.kit(kit).is_some_and(has_pad) {
                self.outside_kit += 1;
                return Some(Vec::new());
            }
        }
        // Its start is a song tick until the pattern is known.
        let written = Note {
            id: NoteId(project.alloc_session_id()),
            start: 0,
            length: note.length,
            pitch: note.pitch,
            velocity: note.velocity,
        };
        let track = project.tracks.iter().find(|t| t.id == self.track)?;
        let start = self.aligned(project, track, note.at.tick);
        let span = start..start.saturating_add(note.length);
        if let Some(spot) = self.spot(project, track, span.clone()) {
            return Some(note_edits(spot, written));
        }
        let clip = self.new_span(project, track, span);
        let written = Note { start, ..written };
        Some(self.new_clip(project, clip, written))
    }

    /// The edits that make a pattern and a clip over `span` holding `note`,
    /// whose start is a song tick.
    fn new_clip(&mut self, project: &mut Project, span: Range<Tick>, note: Note) -> Vec<Edit> {
        let length = span.end - span.start;
        let local = (note.start - span.start).min(length - MIN_LENGTH).max(0);
        let used = project.patterns.iter().map(|p| p.name.as_str());
        let name = first_unused_name("Take", used);
        let pattern = Pattern {
            id: PatternId(project.alloc_id()),
            name,
            length,
            notes: vec![Note {
                start: local,
                length: note.length.min(length - local).max(1),
                ..note
            }],
            ..Pattern::default()
        };
        let clip = Clip {
            id: ClipId(project.alloc_session_id()),
            pattern: pattern.id,
            start: span.start,
            length,
            ..Clip::default()
        };
        self.own_clips.push(clip.id);
        let track = self.track;
        vec![Edit::AddPattern { pattern }, Edit::AddClip { track, clip }]
    }

    /// The tick `note` will be heard at once it is in the project, or its
    /// played start if that is later.
    pub fn heard(&self, project: &Project, note: &TakeNote) -> Tick {
        let Some(track) = project.tracks.iter().find(|t| t.id == self.track) else {
            return note.at.tick;
        };
        let tick = self.aligned(project, track, note.at.tick);
        let shift = clip_at(track, tick).map_or(0, |clip| {
            find_pattern(project, clip.pattern)
                .map_or(0, |p| swing_shift(p.swing, local_of(clip, p.length, tick)))
        });
        note.at.tick.max(tick + shift)
    }

    /// The tick to write a note played at `tick` to. One in the loop stays
    /// there: quantizing it to the loop end, or to before the loop, puts it at
    /// the loop start.
    fn aligned(&self, project: &Project, track: &Track, tick: Tick) -> Tick {
        let aligned = self.track_grid(project, track, tick);
        match self.loop_region {
            Some((from, to)) if tick < to && aligned >= to => from,
            Some((from, to)) if (from..to).contains(&tick) => aligned.max(from),
            _ => aligned.max(0),
        }
    }

    /// `tick` on the grid the take's track has there, the loop aside: what
    /// `Take` asks to tell whether a start rounds to the loop end.
    pub fn on_grid(&self, project: &Project, tick: Tick) -> Tick {
        let track = project.tracks.iter().find(|t| t.id == self.track);
        track.map_or(tick, |track| self.track_grid(project, track, tick))
    }

    /// The clip's swing undone, then snapped on the pattern's grid.
    fn track_grid(&self, project: &Project, track: &Track, tick: Tick) -> Tick {
        let snapped = |at: Tick| self.snap.map_or(at, |grid| snap_nearest(at, grid));
        let under = clip_at(track, tick)
            .and_then(|clip| Some((clip, find_pattern(project, clip.pattern)?)));
        match under {
            Some((clip, pattern)) => {
                let local = local_of(clip, pattern.length, tick);
                let written = snapped(unswing(pattern.swing, local)).min(pattern.length);
                let aligned = tick + written - local;
                // Only quantizing may move a note out of its clip.
                if self.snap.is_none() {
                    aligned.max(clip.start)
                } else {
                    aligned
                }
            }
            None => snapped(tick),
        }
    }

    fn loop_around(&self, tick: Tick) -> Option<(Tick, Tick)> {
        self.loop_region
            .filter(|&(from, to)| (from..to).contains(&tick))
    }

    /// The existing clip for a note over `span`: the one under its start, or
    /// without a loop the take's own clip before it, extended.
    fn spot<'a>(
        &self,
        project: &'a Project,
        track: &'a Track,
        span: Range<Tick>,
    ) -> Option<Spot<'a>> {
        let loops = self.loop_around(span.start).is_some();
        let before = || {
            let ended = track.clips.iter().filter(|c| end_of(c) <= span.start);
            ended.max_by_key(|c| end_of(c)).filter(|_| !loops)
        };
        let clip = clip_at(track, span.start).or_else(before)?;
        let pattern = find_pattern(project, clip.pattern)?;
        let grown = (!loops && span.end > end_of(clip))
            .then(|| self.grown_length(project, clip, span.end))
            .flatten();
        let clip_length = grown.unwrap_or(clip.length);
        let room = clip.start.saturating_add(clip_length) - span.start;
        if room <= 0 {
            return None;
        }
        let edits = grown.map_or_else(Vec::new, |length| {
            vec![
                Edit::SetPatternProps {
                    id: pattern.id,
                    name: pattern.name.clone(),
                    length,
                    swing: pattern.swing,
                },
                Edit::SetClip {
                    track: self.track,
                    clip: Clip {
                        length,
                        ..clip.clone()
                    },
                },
            ]
        });
        let length = grown.unwrap_or(pattern.length);
        Some(Spot {
            pattern,
            length,
            local: local_of(clip, length, span.start),
            room,
            edits,
        })
    }

    /// The length `clip` and its pattern take to reach `end`, in whole bars,
    /// up to the next clip: only for a clip the take made and nobody shares.
    fn grown_length(&self, project: &Project, clip: &Clip, end: Tick) -> Option<Tick> {
        let pattern = find_pattern(project, clip.pattern)?;
        if !self.own_clips.contains(&clip.id) || !plays_alone(project, clip, pattern) {
            return None;
        }
        let track = project.tracks.iter().find(|t| t.id == self.track)?;
        let after = track.clips.iter().map(|c| c.start);
        let next = after.filter(|&s| s >= end_of(clip)).min();
        let bar = bar_len_ticks(project.timing.time_signature);
        let bars = snap_floor(end - clip.start + bar - 1, bar);
        let length = bars
            .min(bar * i64::from(MAX_PATTERN_BARS))
            .min(next.unwrap_or(MAX_TICK) - clip.start);
        (length > clip.length).then_some(length)
    }

    /// Where a new clip for a note over `span` goes: the loop, else from the
    /// note's bar to the bar line at or after its end; in both cases only as
    /// far as the gap between the clips reaches.
    fn new_span(&self, project: &Project, track: &Track, span: Range<Tick>) -> Range<Tick> {
        let (free_from, free_to) = gap_around(track, span.start);
        let (from, to) = self.loop_around(span.start).unwrap_or_else(|| {
            let bar = bar_len_ticks(project.timing.time_signature);
            let from = snap_floor(span.start, bar);
            let to = snap_floor(span.end + bar - 1, bar);
            (from, to.min(from + bar * i64::from(MAX_PATTERN_BARS)))
        });
        from.max(free_from)..to.min(free_to)
    }
}
