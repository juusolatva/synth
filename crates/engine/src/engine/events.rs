//! The live event list: commands that reach instruments at frame 0 of the
//! next block, each for one track or for all of them.

use crate::instrument::{NoteEvent, TimedEvent};

/// `LiveEvent::track` value meaning "every track".
pub(super) const ALL: u8 = 0xFF;

/// A live event with the set of tracks that already saw it (an `ALL` event is
/// handled early by a track whose patch is swapped in the same block).
#[derive(Debug, Clone, Copy)]
pub(super) struct LiveEvent {
    pub(super) track: u8,
    pub(super) event: NoteEvent,
    /// Bit `s`: track slot `s` has handled this event.
    pub(super) consumed: u64,
}

impl LiveEvent {
    pub(super) const EMPTY: Self = Self::new(ALL, NoteEvent::AllOff);

    pub(super) const fn new(track: u8, event: NoteEvent) -> Self {
        Self {
            track,
            event,
            consumed: 0,
        }
    }

    /// Whether `track` still has to see this event.
    fn pending_for(&self, track: u8) -> bool {
        self.track == track || (self.track == ALL && self.consumed >> track & 1 == 0)
    }
}

/// One track's sequencer events of a block, and the pitches held live on it.
#[derive(Debug, Clone, Copy)]
pub(super) struct ScoreEvents<'a> {
    pub(super) events: &'a [TimedEvent],
    /// Bit `pitch`: the song's note-offs for it are left out.
    pub(super) held: u128,
}

impl ScoreEvents<'_> {
    fn releases_held(&self, event: NoteEvent) -> bool {
        match event {
            NoteEvent::Off { pitch } | NoteEvent::On { pitch, vel: 0 } => {
                self.held >> pitch.min(127) & 1 == 1
            }
            _ => false,
        }
    }
}

/// Fills `out` with the events track `track` sees this block: the pending
/// live events at frame 0 in arrival order, then its sequencer events.
/// Returns the count (events that do not fit are dropped).
pub(super) fn fill_track_events(
    live: &[LiveEvent],
    from_score: ScoreEvents,
    track: u8,
    out: &mut [TimedEvent],
) -> usize {
    let mine = live
        .iter()
        .filter(|e| e.pending_for(track))
        .map(|e| TimedEvent {
            frame: 0,
            event: e.event,
        });
    let score = from_score
        .events
        .iter()
        .copied()
        .filter(|e| !from_score.releases_held(e.event));
    let mut n = 0;
    for (slot, ev) in out.iter_mut().zip(mine.chain(score)) {
        *slot = ev;
        n += 1;
    }
    n
}

/// Removes the pending events of `track` from the list (stable compaction)
/// and passes each to `handle`. `ALL` events it has not seen are passed too
/// and marked as seen by it, but they stay for the other tracks.
pub(super) fn take_track_events(
    live: &mut [LiveEvent],
    count: &mut usize,
    track: u8,
    mut handle: impl FnMut(NoteEvent),
) {
    let mut kept = 0;
    for i in 0..*count {
        let mut ev = live[i];
        if ev.pending_for(track) {
            handle(ev.event);
            if ev.track == track {
                continue;
            }
            ev.consumed |= 1 << track;
        }
        live[kept] = ev;
        kept += 1;
    }
    *count = kept;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(pitch: u8) -> NoteEvent {
        NoteEvent::On { pitch, vel: 100 }
    }

    fn unheld(events: &[TimedEvent]) -> ScoreEvents<'_> {
        ScoreEvents { events, held: 0 }
    }

    #[test]
    fn all_events_are_seen_once_per_track() {
        let mut live = [
            LiveEvent::new(1, on(60)),
            LiveEvent::new(ALL, NoteEvent::AllOff),
            LiveEvent::new(2, on(62)),
        ];
        let mut count = 3;
        let mut seen = Vec::new();
        take_track_events(&mut live, &mut count, 1, |e| seen.push(e));
        assert_eq!(seen, [on(60), NoteEvent::AllOff]);
        assert_eq!(count, 2);
        // The ALL event stays for track 2, but not for track 1 again.
        let mut out = [TimedEvent {
            frame: 0,
            event: NoteEvent::AllOff,
        }; 4];
        assert_eq!(
            fill_track_events(&live[..count], unheld(&[]), 2, &mut out),
            2
        );
        assert_eq!(
            fill_track_events(&live[..count], unheld(&[]), 1, &mut out),
            0
        );
    }

    #[test]
    fn score_events_follow_live_events_and_overflow_is_dropped() {
        let live = [LiveEvent::new(0, on(60))];
        let score = [
            TimedEvent {
                frame: 5,
                event: on(64),
            },
            TimedEvent {
                frame: 9,
                event: on(67),
            },
        ];
        let mut out = [score[0]; 2];
        assert_eq!(fill_track_events(&live, unheld(&score), 0, &mut out), 2);
        assert_eq!((out[0].frame, out[1].frame), (0, 5));
    }

    #[test]
    fn score_offs_of_held_pitches_are_left_out() {
        let at = |event| TimedEvent { frame: 3, event };
        let score = [
            at(NoteEvent::Off { pitch: 60 }),
            at(NoteEvent::On { pitch: 60, vel: 0 }),
            at(NoteEvent::Off { pitch: 61 }),
            at(on(60)),
        ];
        let held = ScoreEvents {
            events: &score,
            held: 1 << 60,
        };
        let mut out = [score[0]; 4];
        assert_eq!(fill_track_events(&[], held, 0, &mut out), 2);
        assert_eq!(out[..2], score[2..]);
    }
}
