//! The runtime sequencer (PLAN.md 4.3): turns a compiled [`Score`] into timed
//! note events, one list per track slot, for consecutive windows of song frames.
//!
//! The song position is an integer frame counter (`i64`), so the events of a
//! window depend only on absolute frames, never on how the audio is chopped
//! into windows: advancing by 1, 17, 64, 512 or 1021 frames at a time produces
//! the same events at the same absolute frames (`tests/sequencer.rs`).
//!
//! Everything here is real-time safe. All storage is allocated in
//! [`Sequencer::new`]; later calls never allocate, and an overflow drops the
//! event and counts it (see [`Sequencer::take_dropped_notes`]).
//!
//! # Rules
//! * A note fires in the window `[f0, f0 + n)` when `frame_of(tick) < f0 + n`,
//!   at block-relative frame `frame_of(tick) - f0`. Its off frame is
//!   `frame_of(tick + len_ticks)`, at least one frame after the on.
//! * Within a window the events of a track are sorted by
//!   `(frame, offs before ons, pitch, velocity)`.
//! * Per track there is at most one active entry per pitch. A note-on for an
//!   active pitch replaces its off frame (the synth retriggers the voice), so
//!   the new note sounds its full length.
//! * There is no note chasing: after a seek or a wrap, a note that started
//!   before the new position does not sound.
//! * Cursors are re-derived from the position with a binary search over
//!   `frame_of(tick) < position` (`frame_of` is monotone). An event exactly at
//!   the position has not fired yet, so a score swap never double-triggers.
//! * A score swap keeps the active notes with their original off frames, even
//!   if their track is gone, so nothing sticks.
//! * At a loop wrap every active note of every track is released (a normal
//!   release, so tails ring), the position jumps to the loop start and the
//!   cursors are re-derived. At most [`MAX_WRAPS_PER_WINDOW`] wraps are
//!   handled per window; beyond that the rest of the window emits nothing and
//!   the position keeps wrapping arithmetically.

use project::compile::{Score, ScoreEvent, TrackScore};
use project::ids::MAX_TRACKS;
use project::timing::{TempoSeg, frame_of, tick_of};

use crate::instrument::{NoteEvent, TimedEvent};

/// Simultaneously sounding notes tracked per track.
pub const ACTIVE_NOTES_PER_TRACK: usize = 160;
/// Events one track can produce in one window.
pub const EVENTS_PER_TRACK: usize = 1024;
/// Loop wraps handled per window before the position wraps arithmetically.
pub const MAX_WRAPS_PER_WINDOW: u32 = 8;

/// One stretch per wrap, and the rest of the window.
const MAX_SEGMENTS: usize = MAX_WRAPS_PER_WINDOW as usize + 1;

/// A sounding note whose off is still to come.
#[derive(Debug, Clone, Copy)]
struct ActiveNote {
    pitch: u8,
    /// Absolute song frame of the note-off.
    off_frame: i64,
}

/// The notes of one track that were started and not yet released: a fixed
/// array with at most one entry per pitch.
#[derive(Debug)]
pub struct ActiveNotes {
    entries: [ActiveNote; ACTIVE_NOTES_PER_TRACK],
    len: usize,
}

impl ActiveNotes {
    fn new() -> Self {
        Self {
            entries: [ActiveNote {
                pitch: 0,
                off_frame: 0,
            }; ACTIVE_NOTES_PER_TRACK],
            len: 0,
        }
    }

    /// Number of sounding notes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn find(&self, pitch: u8) -> Option<usize> {
        self.entries[..self.len]
            .iter()
            .position(|e| e.pitch == pitch)
    }
}

/// Where a window's frames land in the block-relative event frames.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Segment {
    /// First song frame of the segment.
    pub(crate) start: i64,
    /// One past the last song frame.
    pub(crate) end: i64,
    /// Block-relative frame that `start` corresponds to.
    pub(crate) rel0: i64,
}

impl Segment {
    const EMPTY: Self = Self {
        start: 0,
        end: 0,
        rel0: 0,
    };

    /// Block-relative frame of song frame `f` (clamped to the segment start).
    pub(crate) fn rel(&self, f: i64) -> u16 {
        u16::try_from(self.rel0 + (f.max(self.start) - self.start)).unwrap_or(u16::MAX)
    }
}

#[derive(Debug)]
struct Slot {
    cursor: usize,
    active: ActiveNotes,
    events: Vec<TimedEvent>,
}

impl Slot {
    fn new() -> Self {
        Self {
            cursor: 0,
            active: ActiveNotes::new(),
            events: Vec::with_capacity(EVENTS_PER_TRACK),
        }
    }

    /// Sort key: frame, offs before ons, then pitch and velocity so that the
    /// order never depends on the order the events were produced in.
    fn sort_key(e: &TimedEvent) -> (u16, u8, u8, u8) {
        match e.event {
            NoteEvent::Off { pitch } => (e.frame, 0, pitch, 0),
            NoteEvent::On { pitch, vel } => (e.frame, 1, pitch, vel),
            _ => (e.frame, 2, 0, 0),
        }
    }

    /// Appends an off. The on-admission rule in [`Self::start_note`] keeps
    /// room for the off of every active note, so this does not overflow.
    fn push_off(&mut self, frame: u16, pitch: u8, dropped: &mut u32) {
        if self.events.len() < EVENTS_PER_TRACK {
            self.events.push(TimedEvent {
                frame,
                event: NoteEvent::Off { pitch },
            });
        } else {
            *dropped += 1;
        }
    }

    /// Emits the offs of every active note due before song frame `bound`.
    fn flush_offs_before(&mut self, bound: i64, seg: &Segment, dropped: &mut u32) {
        let mut i = 0;
        while i < self.active.len {
            let a = self.active.entries[i];
            if a.off_frame < bound {
                self.push_off(seg.rel(a.off_frame), a.pitch, dropped);
                self.active.len -= 1;
                self.active.entries[i] = self.active.entries[self.active.len];
            } else {
                i += 1;
            }
        }
    }

    /// Emits an off for every active note at block frame `frame`.
    fn release_all_at(&mut self, frame: u16, dropped: &mut u32) {
        for i in 0..self.active.len {
            let pitch = self.active.entries[i].pitch;
            self.push_off(frame, pitch, dropped);
        }
        self.active.len = 0;
    }

    /// Starts a note at song frame `f`: emits the on and records the off.
    ///
    /// The on is admitted only if the event list keeps room for the off of
    /// every active note, so an off can never be lost (a lost off would stick
    /// the note). Otherwise the whole note is dropped and counted.
    fn start_note(&mut self, ev: &ScoreEvent, f: i64, off_frame: i64, seg: &Segment, d: &mut u32) {
        let existing = self.active.find(ev.pitch);
        let entries_after = self.active.len + usize::from(existing.is_none());
        if existing.is_none() && self.active.len == ACTIVE_NOTES_PER_TRACK
            || self.events.len() + 1 + entries_after > EVENTS_PER_TRACK
        {
            *d += 1;
            return;
        }
        self.events.push(TimedEvent {
            frame: seg.rel(f),
            event: NoteEvent::On {
                pitch: ev.pitch,
                vel: ev.velocity,
            },
        });
        // At least one frame after the on, or the off would sort before it.
        let off_frame = off_frame.max(f.saturating_add(1));
        match existing {
            Some(i) => self.active.entries[i].off_frame = off_frame,
            None => {
                self.active.entries[self.active.len] = ActiveNote {
                    pitch: ev.pitch,
                    off_frame,
                };
                self.active.len += 1;
            }
        }
    }

    /// Fires everything due in `seg` for this track.
    fn run(&mut self, track: Option<&TrackScore>, tempo: &[TempoSeg], seg: &Segment, d: &mut u32) {
        if let Some(track) = track {
            while let Some(ev) = track.events.get(self.cursor) {
                let f = frame_of(ev.tick, tempo);
                if f >= seg.end {
                    break;
                }
                self.cursor += 1;
                // An off at the same frame as an on goes first.
                self.flush_offs_before(f.saturating_add(1), seg, d);
                let off = frame_of(ev.tick.saturating_add(i64::from(ev.len_ticks)), tempo);
                self.start_note(ev, f, off, seg, d);
            }
        }
        self.flush_offs_before(seg.end, seg, d);
    }

    fn rederive(&mut self, track: Option<&TrackScore>, tempo: &[TempoSeg], position: i64) {
        self.cursor = track.map_or(0, |t| {
            t.events
                .partition_point(|ev| frame_of(ev.tick, tempo) < position)
        });
    }
}

/// `frame` of the tempo map `from`, as the frame of the same musical position
/// in `to`. A frame inside a tick keeps its fraction of that tick (rounded to
/// the nearest frame) but stays strictly after the tick's start, so rounding
/// never lands it back on an event that already played; a frame on a tick
/// start maps to the new start (that event has not played yet).
#[must_use]
pub fn retime(frame: i64, from: &[TempoSeg], to: &[TempoSeg]) -> i64 {
    let tick = tick_of(frame, from);
    let (start, end) = (frame_of(tick, from), frame_of(tick.saturating_add(1), from));
    let (new_start, new_end) = (frame_of(tick, to), frame_of(tick.saturating_add(1), to));
    if frame <= start || end <= start {
        return new_start;
    }
    let fraction = (frame - start) as f64 / (end - start) as f64;
    let moved = new_start.saturating_add((fraction * (new_end - new_start) as f64).round() as i64);
    if new_end > new_start {
        moved.clamp(new_start.saturating_add(1), new_end)
    } else {
        new_start
    }
}

/// The loop bounds in frames, or `None` if there is no usable loop.
fn loop_frames(score: &Score) -> Option<(i64, i64)> {
    let (start, end) = score.loop_region?;
    let (ls, le) = (frame_of(start, &score.tempo), frame_of(end, &score.tempo));
    (le > ls).then_some((ls, le))
}

/// Per-track playback state for all [`MAX_TRACKS`] slots. See the module docs.
#[derive(Debug)]
pub struct Sequencer {
    /// Song position in frames: the first frame of the next window.
    position: i64,
    /// True once the position was reached by playing (not by a seek). Only
    /// then does a position exactly at the loop end wrap.
    armed: bool,
    slots: Vec<Slot>,
    dropped_notes: u32,
    /// The stretches of song the last window played, in order.
    segments: [Segment; MAX_SEGMENTS],
    segment_count: usize,
}

impl Default for Sequencer {
    fn default() -> Self {
        Self::new()
    }
}

impl Sequencer {
    /// Preallocates all slots. Call off the audio thread.
    #[must_use]
    pub fn new() -> Self {
        Self {
            position: 0,
            armed: false,
            slots: (0..MAX_TRACKS).map(|_| Slot::new()).collect(),
            dropped_notes: 0,
            segments: [Segment::EMPTY; MAX_SEGMENTS],
            segment_count: 0,
        }
    }

    /// The song position in frames (negative during a count-in).
    #[must_use]
    pub fn position(&self) -> i64 {
        self.position
    }

    /// Moves the position and forgets the active notes without emitting
    /// anything (the caller releases the instrument itself). Call
    /// [`Self::rederive`] afterwards if a score is installed.
    pub fn set_position(&mut self, frame: i64) {
        self.position = frame;
        self.armed = false;
        self.release_all();
    }

    /// Carries the position and every sounding note's off deadline from the
    /// tempo map `from` to `to` (by musical position), keeping the armed flag.
    /// A score swap with another map calls this, then [`Self::rederive`]. No
    /// allocation: bounded by the active tables.
    pub fn retime(&mut self, from: &[TempoSeg], to: &[TempoSeg]) {
        self.position = retime(self.position, from, to);
        for s in &mut self.slots {
            let len = s.active.len;
            for a in &mut s.active.entries[..len] {
                a.off_frame = retime(a.off_frame, from, to);
            }
        }
    }

    /// Forgets all active notes without emitting events (stop, pause, seek).
    pub fn release_all(&mut self) {
        for s in &mut self.slots {
            s.active.len = 0;
        }
    }

    /// [`Self::release_all`] for one slot: its instrument is going away.
    pub(crate) fn release_slot(&mut self, slot: usize) {
        if let Some(s) = self.slots.get_mut(slot) {
            s.active.len = 0;
        }
    }

    /// Re-derives every cursor from the current position. Used for a seek, a
    /// wrap and a score swap. Active notes are kept.
    pub fn rederive(&mut self, score: &Score) {
        for (i, slot) in self.slots.iter_mut().enumerate() {
            let track = score.tracks.get(i).and_then(|t| t.as_deref());
            slot.rederive(track, &score.tempo, self.position);
        }
    }

    /// Moves the position and re-derives the cursors.
    pub fn seek(&mut self, score: &Score, frame: i64) {
        self.set_position(frame);
        self.rederive(score);
    }

    /// The events of slot `slot` produced by the last [`Self::advance`], in
    /// order, with block-relative frames.
    #[must_use]
    pub fn events(&self, slot: usize) -> &[TimedEvent] {
        self.slots.get(slot).map_or(&[], |s| &s.events)
    }

    /// Number of notes of `slot` that were started and not yet released.
    #[must_use]
    pub fn active_notes(&self, slot: usize) -> usize {
        self.slots.get(slot).map_or(0, |s| s.active.len)
    }

    /// Whether `slot` started a note of `pitch` and has not released it.
    pub(crate) fn is_active(&self, slot: usize, pitch: u8) -> bool {
        self.slots
            .get(slot)
            .is_some_and(|s| s.active.find(pitch).is_some())
    }

    /// Notes dropped since the last call because an event list or an active
    /// table was full.
    pub fn take_dropped_notes(&mut self) -> u32 {
        std::mem::take(&mut self.dropped_notes)
    }

    /// Advances the position by `n` frames without a score: no events.
    pub fn advance_idle(&mut self, n: usize) {
        for s in &mut self.slots {
            s.events.clear();
        }
        let start = self.position;
        self.position = start.saturating_add(n as i64);
        self.armed = true;
        self.segments[0] = Segment {
            start,
            end: self.position,
            rel0: 0,
        };
        self.segment_count = 1;
    }

    /// The song frames the last [`Self::advance`] or [`Self::advance_idle`]
    /// played: one stretch, or one more per loop wrap.
    pub(crate) fn segments(&self) -> &[Segment] {
        &self.segments[..self.segment_count]
    }

    /// Whether the next window starts with a loop wrap: the position was
    /// played up to the loop end.
    pub(crate) fn wraps_at_start(&self, score: &Score) -> bool {
        self.armed && loop_frames(score).is_some_and(|(_, le)| self.position == le)
    }

    /// Produces the events of the window `[position, position + n)` and moves
    /// the position to its end (or past a loop wrap). Returns the number of
    /// loop wraps in the window. Event frames are relative to the window
    /// start, so `n` must be at most `u16::MAX`.
    pub fn advance(&mut self, score: &Score, n: usize) -> u32 {
        for s in &mut self.slots {
            s.events.clear();
        }
        self.segment_count = 0;
        let mut end = self.position.saturating_add(n as i64);
        let lp = loop_frames(score);
        let mut seg = Segment {
            start: self.position,
            end,
            rel0: 0,
        };
        let mut wraps = 0;
        loop {
            // Wraps if the window reaches past the loop end. A window that
            // ends exactly at the loop end wraps at the start of the next one.
            let due = lp
                .filter(|&(_, le)| end > le && (seg.start < le || (seg.start == le && self.armed)));
            let Some((ls, le)) = due else {
                self.run_slots(score, &seg);
                self.position = end;
                self.armed = true;
                self.sort_events();
                return wraps;
            };
            if wraps == MAX_WRAPS_PER_WINDOW {
                return self.wrap_arithmetically(score, wraps, end, ls, le);
            }
            self.run_slots(score, &Segment { end: le, ..seg });
            let wrap_frame = seg.rel(le);
            for s in &mut self.slots {
                s.release_all_at(wrap_frame, &mut self.dropped_notes);
            }
            self.position = ls;
            self.rederive(score);
            wraps += 1;
            // The rest of the window plays on from the loop start.
            end = ls + (end - le);
            seg = Segment {
                start: ls,
                end,
                rel0: i64::from(wrap_frame),
            };
        }
    }

    /// The wrap limit was hit: the rest of the window emits no events and the
    /// position wraps by arithmetic, so it never leaves the loop. Returns the
    /// total number of wraps.
    fn wrap_arithmetically(
        &mut self,
        score: &Score,
        wraps: u32,
        end: i64,
        ls: i64,
        le: i64,
    ) -> u32 {
        let len = le - ls;
        let from_start = end - ls;
        self.position = ls + from_start % len;
        self.armed = true;
        self.rederive(score);
        self.sort_events();
        wraps + u32::try_from(from_start / len).unwrap_or(u32::MAX)
    }

    fn sort_events(&mut self) {
        for s in &mut self.slots {
            s.events.sort_unstable_by_key(Slot::sort_key);
        }
    }

    fn run_slots(&mut self, score: &Score, seg: &Segment) {
        if let Some(slot) = self.segments.get_mut(self.segment_count) {
            *slot = *seg;
            self.segment_count += 1;
        }
        for (i, slot) in self.slots.iter_mut().enumerate() {
            let track = score.tracks.get(i).and_then(|t| t.as_deref());
            slot.run(track, &score.tempo, seg, &mut self.dropped_notes);
        }
    }
}
