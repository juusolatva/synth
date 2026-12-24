//! Notes played by hand, and which pitches are held.
//!
//! Voices have no owner, so a note-off from the song would cut a held key of
//! the same pitch, and the reverse. The engine remembers the held pitches:
//! the song's offs for them are filtered out (`fill_track_events`), and a
//! key's off is not forwarded while the song still sounds that pitch, because
//! the song sends its own later. A pitch held from two places is one note:
//! the first off releases it.

use project::ids::MAX_TRACKS;

use super::Engine;
use super::events::ALL;
use crate::instrument::NoteEvent;
use crate::live::{LiveNote, MAX_LIVE_PER_BLOCK};

impl Engine {
    /// Applies the queued live notes, after the block's commands.
    pub(super) fn drain_live(&mut self) {
        for _ in 0..MAX_LIVE_PER_BLOCK {
            let Ok(note) = self.live_queue.pop() else {
                break;
            };
            self.play(note);
        }
    }

    /// A key down or up, from a command or the live queue. Dropped if the
    /// track has no instrument.
    pub(super) fn play(&mut self, LiveNote { track, pitch, vel }: LiveNote) {
        if !self.has_instrument(track) {
            return;
        }
        let pitch = pitch.min(127);
        self.report(LiveNote { track, pitch, vel });
        let slot = usize::from(track);
        let bit = 1u128 << pitch;
        if vel > 0 {
            self.held[slot] |= bit;
            self.push_event(track, NoteEvent::On { pitch, vel });
            return;
        }
        self.held[slot] &= !bit;
        // Read before this block's advance.
        if !self.sequencer.is_active(slot, pitch) {
            self.push_event(track, NoteEvent::Off { pitch });
        }
    }

    /// Releases everything on every track, and forgets the held keys and the
    /// song's sounding notes: a key pressed later releases itself.
    pub(super) fn all_off(&mut self) {
        self.held = [0; MAX_TRACKS];
        self.sequencer.release_all();
        self.push_event(ALL, NoteEvent::AllOff);
    }

    /// Like [`Engine::all_off`], for one track whose instrument is going away.
    pub(super) fn forget_notes(&mut self, track: u8) {
        if let Some(held) = self.held.get_mut(usize::from(track)) {
            *held = 0;
            self.sequencer.release_slot(usize::from(track));
        }
    }
}
