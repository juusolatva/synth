//! MIDI messages to live notes: which track each held key plays, so that its
//! note-off finds it again. Pure; a frontend feeds it the raw bytes.

use engine::live::{LiveNote, LiveProducer};

/// Controllers that release every note: All Sound Off and All Notes Off.
const ALL_SOUND_OFF: u8 = 120;
const ALL_NOTES_OFF: u8 = 123;

/// Where the router's notes go: the engine's live queue, or a test's list.
pub trait LiveSink {
    /// Queues a note, or hands it back if there is no room.
    ///
    /// # Errors
    /// The note, if the queue is full.
    fn push(&mut self, note: LiveNote) -> Result<(), LiveNote>;
}

impl LiveSink for LiveProducer {
    fn push(&mut self, note: LiveNote) -> Result<(), LiveNote> {
        LiveProducer::push(self, note)
    }
}

/// What the router knows about one key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum KeyState {
    #[default]
    Free,
    /// Sounding on this track slot.
    Down(u8),
    /// Released, but the queue was full: this track is still owed the off.
    Owed(u8),
}

/// A MIDI key number, 0 to 127.
#[derive(Debug, Clone, Copy)]
struct Pitch(u8);

/// A note-on's velocity, 1 to 127.
#[derive(Debug, Clone, Copy)]
struct Velocity(u8);

/// What a message asks for.
#[derive(Debug, Clone, Copy)]
enum Message {
    On(Pitch, Velocity),
    Off(Pitch),
    ReleaseAll,
}

/// Reads a note or a release of all notes; anything else is `None`.
fn parse(msg: &[u8]) -> Option<Message> {
    let [status, pitch, value, ..] = *msg else {
        return None;
    };
    if pitch.max(value) >= 0x80 {
        return None;
    }
    match status & 0xF0 {
        0x90 if value > 0 => Some(Message::On(Pitch(pitch), Velocity(value))),
        0x80 | 0x90 => Some(Message::Off(Pitch(pitch))),
        0xB0 if matches!(pitch, ALL_SOUND_OFF | ALL_NOTES_OFF) => Some(Message::ReleaseAll),
        _ => None,
    }
}

/// Routes MIDI input to the track being edited. All channels are one.
#[derive(Debug)]
pub struct MidiRouter<S = LiveProducer> {
    live: Option<S>,
    target: Option<u8>,
    keys: [KeyState; 128],
}

impl<S> Default for MidiRouter<S> {
    fn default() -> Self {
        Self {
            live: None,
            target: None,
            keys: [KeyState::Free; 128],
        }
    }
}

impl<S: LiveSink> MidiRouter<S> {
    /// Connects a new engine's queue. Its predecessor's notes are gone with
    /// it, so no key counts as held.
    pub fn attach(&mut self, live: S) {
        self.live = Some(live);
        self.keys = [KeyState::Free; 128];
    }

    /// The track slot the next note-ons play, also retrying owed note-offs.
    pub fn set_target(&mut self, target: Option<u8>) {
        self.target = target;
        self.retry_owed();
    }

    /// Takes one MIDI message with its status byte. Anything but a note or a
    /// release of all notes is ignored.
    pub fn feed(&mut self, msg: &[u8]) {
        match parse(msg) {
            Some(Message::On(pitch, vel)) => self.note_on(pitch, vel),
            Some(Message::Off(pitch)) => self.note_off(pitch),
            Some(Message::ReleaseAll) => self.release_all(),
            None => {}
        }
        self.retry_owed();
    }

    /// Releases every held note.
    pub fn release_all(&mut self) {
        for pitch in 0..128 {
            self.note_off(Pitch(pitch));
        }
        self.retry_owed();
    }

    fn note_on(&mut self, pitch: Pitch, vel: Velocity) {
        let target = self.target;
        // A note of this pitch on another track ends first.
        let elsewhere = self.track_of(pitch).filter(|t| Some(*t) != target);
        if elsewhere.is_some() && !self.release(pitch) {
            return;
        }
        if let Some(track) = target
            && self.send(LiveNote {
                track,
                pitch: pitch.0,
                vel: vel.0,
            })
        {
            *self.key(pitch) = KeyState::Down(track);
        }
    }

    fn key(&mut self, pitch: Pitch) -> &mut KeyState {
        &mut self.keys[usize::from(pitch.0)]
    }

    /// The track that still has to hear the end of `pitch`.
    fn track_of(&mut self, pitch: Pitch) -> Option<u8> {
        match *self.key(pitch) {
            KeyState::Free => None,
            KeyState::Down(track) | KeyState::Owed(track) => Some(track),
        }
    }

    fn note_off(&mut self, pitch: Pitch) {
        if matches!(self.key(pitch), KeyState::Down(_)) {
            self.release(pitch);
        }
    }

    /// Sends the off of a key that has a track, or keeps it owed. Returns
    /// whether nothing is owed any more.
    fn release(&mut self, pitch: Pitch) -> bool {
        let Some(track) = self.track_of(pitch) else {
            return true;
        };
        let off = LiveNote {
            track,
            pitch: pitch.0,
            vel: 0,
        };
        let sent = self.send(off);
        *self.key(pitch) = if sent {
            KeyState::Free
        } else {
            KeyState::Owed(track)
        };
        sent
    }

    fn retry_owed(&mut self) {
        for pitch in (0..128).map(Pitch) {
            if matches!(self.key(pitch), KeyState::Owed(_)) && !self.release(pitch) {
                break;
            }
        }
    }

    fn send(&mut self, note: LiveNote) -> bool {
        self.live
            .as_mut()
            .is_some_and(|live| live.push(note).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    /// A queue with `room` free slots that records what it took.
    #[derive(Debug, Default)]
    struct Queue {
        notes: Vec<(u8, u8, u8)>,
        room: usize,
    }

    #[derive(Debug, Clone, Default)]
    struct Sink(Rc<RefCell<Queue>>);

    impl LiveSink for Sink {
        fn push(&mut self, note: LiveNote) -> Result<(), LiveNote> {
            let mut q = self.0.borrow_mut();
            if q.room == 0 {
                return Err(note);
            }
            q.room -= 1;
            q.notes.push((note.track, note.pitch, note.vel));
            Ok(())
        }
    }

    impl Sink {
        fn room(&self, room: usize) {
            self.0.borrow_mut().room = room;
        }

        /// `(track, pitch, velocity)` taken since the last call.
        fn take(&self) -> Vec<(u8, u8, u8)> {
            std::mem::take(&mut self.0.borrow_mut().notes)
        }
    }

    fn router() -> (MidiRouter<Sink>, Sink) {
        let sink = Sink::default();
        sink.room(1000);
        let mut router = MidiRouter::default();
        router.attach(sink.clone());
        router.set_target(Some(0));
        (router, sink)
    }

    #[test]
    fn notes_on_any_channel_end_on_the_track_they_started_on() {
        // Each step is the target track and a message.
        type Case = (&'static [(u8, [u8; 3])], &'static [(u8, u8, u8)]);
        let cases: [Case; 3] = [
            (
                &[
                    (0, [0x90, 60, 90]),
                    (0, [0x80, 60, 40]),
                    (0, [0x9F, 61, 1]),
                    (0, [0x93, 61, 0]),
                ],
                &[(0, 60, 90), (0, 60, 0), (0, 61, 1), (0, 61, 0)],
            ),
            // The target changes while a key is held.
            (
                &[
                    (0, [0x90, 60, 90]),
                    (2, [0x90, 62, 80]),
                    (2, [0x80, 60, 0]),
                    (2, [0x80, 62, 0]),
                ],
                &[(0, 60, 90), (2, 62, 80), (0, 60, 0), (2, 62, 0)],
            ),
            // A second press on another track ends the first.
            (
                &[
                    (0, [0x90, 60, 90]),
                    (0, [0x90, 60, 91]),
                    (1, [0x90, 60, 92]),
                ],
                &[(0, 60, 90), (0, 60, 91), (0, 60, 0), (1, 60, 92)],
            ),
        ];
        for (steps, notes) in cases {
            let (mut r, sink) = router();
            for (target, msg) in steps {
                r.set_target(Some(*target));
                r.feed(msg);
            }
            assert_eq!(sink.take(), notes);
        }
    }

    #[test]
    fn other_and_broken_messages_are_ignored() {
        let (mut r, sink) = router();
        for msg in [
            &[][..],
            &[0x90],
            &[0x90, 60],
            &[0x90, 0x80, 90],
            &[0x90, 60, 0xFF],
            &[0x40, 60, 90],
            &[0xA0, 60, 90],
            &[0xB0, 64, 127],
            &[0xC0, 3],
            &[0xE0, 0, 64],
            &[0xF8],
            &[0x80, 60, 0],
        ] {
            r.feed(msg);
        }
        assert_eq!(sink.take(), []);
    }

    #[test]
    fn controllers_120_and_123_release_everything() {
        for controller in [120, 123] {
            let (mut r, sink) = router();
            r.feed(&[0x90, 60, 90]);
            r.feed(&[0x90, 64, 90]);
            sink.take();
            r.feed(&[0xB2, controller, 0]);
            assert_eq!(sink.take(), [(0, 60, 0), (0, 64, 0)]);
            r.feed(&[0x80, 60, 0]);
            assert_eq!(sink.take(), [], "already released");
        }
    }

    #[test]
    fn without_a_target_nothing_starts_but_held_keys_still_end() {
        let (mut r, sink) = router();
        r.feed(&[0x90, 60, 90]);
        r.set_target(None);
        r.feed(&[0x90, 62, 90]);
        r.feed(&[0x80, 60, 0]);
        r.feed(&[0x80, 62, 0]);
        assert_eq!(sink.take(), [(0, 60, 90), (0, 60, 0)]);
    }

    #[test]
    fn a_full_queue_drops_presses_and_owes_releases() {
        let (mut r, sink) = router();
        r.feed(&[0x90, 60, 90]);
        r.feed(&[0x90, 64, 90]);
        sink.room(0);
        r.feed(&[0x90, 67, 90]);
        r.feed(&[0x80, 60, 0]);
        r.feed(&[0x80, 64, 0]);
        r.feed(&[0x80, 67, 0]);
        assert_eq!(sink.take(), [(0, 60, 90), (0, 64, 90)]);
        sink.room(1);
        r.set_target(Some(0));
        assert_eq!(sink.take(), [(0, 60, 0)], "one slot, one owed off");
        sink.room(10);
        r.feed(&[0xF8]);
        assert_eq!(sink.take(), [(0, 64, 0)], "the next message retries");
    }

    #[test]
    fn an_owed_key_pressed_again() {
        let (mut r, sink) = router();
        r.feed(&[0x90, 60, 90]);
        sink.room(0);
        r.feed(&[0x80, 60, 0]);
        sink.take();
        // Same track: it is down again, and its release ends it.
        sink.room(1);
        r.feed(&[0x90, 60, 70]);
        sink.room(1);
        r.feed(&[0x80, 60, 0]);
        assert_eq!(sink.take(), [(0, 60, 70), (0, 60, 0)]);
        // Another track: the owed off goes first, or nothing starts.
        r.feed(&[0x90, 60, 90]);
        sink.room(1);
        r.feed(&[0x90, 61, 90]);
        r.feed(&[0x80, 61, 0]);
        r.set_target(Some(1));
        sink.take();
        r.feed(&[0x90, 61, 90]);
        assert_eq!(sink.take(), []);
        sink.room(10);
        r.feed(&[0x90, 61, 50]);
        assert_eq!(sink.take(), [(0, 61, 0), (1, 61, 50)]);
    }

    #[test]
    fn a_new_engine_holds_no_keys() {
        let (mut r, sink) = router();
        r.feed(&[0x90, 60, 90]);
        let fresh = Sink::default();
        fresh.room(10);
        r.attach(fresh.clone());
        r.feed(&[0x80, 60, 0]);
        r.release_all();
        assert_eq!(fresh.take(), []);
        r.feed(&[0x90, 60, 90]);
        assert_eq!(fresh.take(), [(0, 60, 90)]);
        assert_eq!(sink.take(), [(0, 60, 90)]);
    }

    #[test]
    fn without_an_engine_nothing_is_held() {
        let mut r: MidiRouter<Sink> = MidiRouter::default();
        r.set_target(Some(0));
        r.feed(&[0x90, 60, 90]);
        assert_eq!(r.keys[60], KeyState::Free);
    }
}
