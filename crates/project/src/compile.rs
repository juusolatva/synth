//! Compiling a [`Project`] to a [`Score`] for the engine (PLAN.md 4.2).
//!
//! # Rules (as implemented)
//! For each non-muted clip of a track, with pattern `P` of length `L`:
//! * `offset' = clip.offset mod L`. The clip plays pattern positions from
//!   `offset'`, wrapping every `L`, for `clip.length` ticks.
//! * A note at pattern position `s` (only `0 <= s < L` is played; later notes are
//!   ignored) appears at clip-relative `r = s' - offset' + k*L` for every integer
//!   `k >= 0` with `0 <= r < clip.length`, where `s'` is the swung start.
//! * Swing is pattern-local and applied before placement: with `g = PPQ/4` and
//!   `i = s.div_euclid(g)`, an odd `i` moves the start by
//!   `round(swing * g * 2/3)` ticks. The length is kept. The swung start is not
//!   wrapped back into the pattern.
//! * A note whose start lands at or after the clip end is dropped. A note that
//!   crosses the clip end is truncated to end there (length stays `>= 1`).
//! * Events are sorted by `(tick, pitch, velocity, len_ticks)`.
//! * A track emits at most [`MAX_EVENTS_PER_TRACK`] events (a hostile file with a
//!   1-tick pattern looped over 2^40 ticks must not exhaust memory); later
//!   events are cut.
//! * `song_end` is the latest clip end over all tracks (0 if none), counting
//!   muted clips too.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::dirty::Dirty;
use crate::ids::{MAX_TRACKS, TrackId};
use crate::model::{Clip, Pattern, Project, Track};
use crate::timing::{PPQ, TempoSeg, Tick, snap_floor, tempo_segments};
use crate::validate::find_pattern;

/// Upper bound of events one track compiles to. At 16 bytes per event that is
/// 1 MiB per track, so a full song of [`MAX_TRACKS`] (64) hostile tracks stays
/// within 64 MiB; a real track has a small fraction of this.
pub const MAX_EVENTS_PER_TRACK: usize = 1 << 16;

/// A note-on with a length, at an absolute song tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ScoreEvent {
    /// Start tick.
    pub tick: Tick,
    /// MIDI pitch.
    pub pitch: u8,
    /// Velocity `1..=127`.
    pub velocity: u8,
    /// Length in ticks (saturating at `u32::MAX`).
    pub len_ticks: u32,
}

/// One track's compiled events, sorted by `(tick, pitch)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackScore {
    /// The events.
    pub events: Box<[ScoreEvent]>,
}

/// Everything the engine needs to play a song.
#[derive(Debug, Clone, PartialEq)]
pub struct Score {
    /// Per slot (length [`MAX_TRACKS`]); `None` for an unused slot.
    pub tracks: Vec<Option<Arc<TrackScore>>>,
    /// Tempo segments for the sample rate given at compile time.
    pub tempo: Vec<TempoSeg>,
    /// Loop `(start, end)` in ticks.
    pub loop_region: Option<(Tick, Tick)>,
    /// Latest clip end over all tracks.
    pub song_end: Tick,
    /// Increases with every compile of one [`Compiler`].
    pub version: u64,
}

/// How much later than written a note at pattern position `start` plays.
#[must_use]
pub fn swing_shift(swing: f32, start: Tick) -> Tick {
    let g = PPQ / 4;
    if start.div_euclid(g) % 2 == 0 {
        return 0;
    }
    (f64::from(swing) * g as f64 * 2.0 / 3.0).round() as Tick
}

/// The pattern position to write for a note that is to play at `heard`: the
/// swing is taken off again in an odd 1/16 cell, but not past the cell's
/// start.
#[must_use]
pub fn unswing(swing: f32, heard: Tick) -> Tick {
    (heard - swing_shift(swing, heard)).max(snap_floor(heard, PPQ / 4))
}

/// Appends the events of one clip.
fn compile_clip(clip: &Clip, pat: &Pattern, out: &mut Vec<ScoreEvent>) {
    if out.len() >= MAX_EVENTS_PER_TRACK {
        return;
    }
    let len = pat.length.max(1);
    let offset = clip.offset.rem_euclid(len);
    // Swung (pattern-local) notes that are played at all.
    let notes: Vec<_> = pat
        .notes
        .iter()
        .filter(|n| (0..len).contains(&n.start))
        .map(|n| (n.start + swing_shift(pat.swing, n.start) - offset, n))
        .collect();
    if notes.is_empty() {
        return;
    }
    let mut base: Tick = 0; // k * L
    while base - offset < clip.length {
        for &(rel, n) in &notes {
            let r = rel + base;
            if r < 0 || r >= clip.length {
                continue;
            }
            if out.len() >= MAX_EVENTS_PER_TRACK {
                return;
            }
            let room = clip.length - r;
            out.push(ScoreEvent {
                tick: clip.start + r,
                pitch: n.pitch,
                velocity: n.velocity,
                len_ticks: u32::try_from(n.length.min(room).max(1)).unwrap_or(u32::MAX),
            });
        }
        base += len;
    }
}

/// Compiles one track (pure).
#[must_use]
pub fn compile_track(project: &Project, track: &Track) -> TrackScore {
    let mut events = Vec::new();
    for clip in track.clips.iter().filter(|c| !c.muted) {
        if events.len() >= MAX_EVENTS_PER_TRACK {
            break;
        }
        if let Some(pat) = find_pattern(project, clip.pattern) {
            compile_clip(clip, pat, &mut events);
        }
    }
    events.sort_unstable();
    TrackScore {
        events: events.into_boxed_slice(),
    }
}

/// Incremental compiler: caches one `Arc<TrackScore>` per track.
#[derive(Debug, Default)]
pub struct Compiler {
    cache: BTreeMap<TrackId, Arc<TrackScore>>,
    version: u64,
}

impl Compiler {
    /// A compiler with an empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Compiles `project`, rebuilding only tracks in `dirty.tracks` (all of them
    /// if `dirty.all_tracks`) and tracks not yet cached. Untouched tracks reuse
    /// their cached `Arc`. Cache entries of removed tracks are dropped.
    pub fn compile(&mut self, project: &Project, dirty: &Dirty, sample_rate: u32) -> Score {
        self.cache
            .retain(|id, _| project.tracks.iter().any(|t| t.id == *id));
        let mut tracks: Vec<Option<Arc<TrackScore>>> = vec![None; MAX_TRACKS];
        let mut song_end: Tick = 0;
        for t in &project.tracks {
            let rebuild =
                dirty.all_tracks || dirty.tracks.contains(&t.id) || !self.cache.contains_key(&t.id);
            if rebuild {
                self.cache.insert(t.id, Arc::new(compile_track(project, t)));
            }
            if let Some(slot) = tracks.get_mut(usize::from(t.slot.0)) {
                *slot = self.cache.get(&t.id).cloned();
            }
            for c in &t.clips {
                song_end = song_end.max(c.start.saturating_add(c.length));
            }
        }
        self.version += 1;
        Score {
            tracks,
            tempo: tempo_segments(&project.timing.tempo, sample_rate),
            loop_region: project.loop_region.as_ref().map(|l| (l.start, l.end)),
            song_end,
            version: self.version,
        }
    }
}

/// Compiles everything with a fresh [`Compiler`].
#[must_use]
pub fn compile_all(project: &Project, sample_rate: u32) -> Score {
    Compiler::new().compile(project, &Dirty::default(), sample_rate)
}
