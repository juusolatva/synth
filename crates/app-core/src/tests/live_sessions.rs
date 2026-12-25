//! Random sessions of live input against a real engine: computer keys, MIDI
//! bytes and Insert mode, mixed with edits, undo, loads, track, pattern and
//! instrument changes and the transport. Once every key is up no note may be
//! held or sound, and the engine has what a fresh build of the project has.

use engine::Engine;
use project::edit::Edit;
use project::ids::MAX_TRACKS;
use project::model::Project;
use proptest::prelude::*;

use super::midi::Inputs;
use super::mirror::{check, mirror, settle, start_app};
use super::piano::key;
use super::{note, press, type_command};
use crate::{Action, App, KeyPhase, Mode};

/// Every layout key, all released at the end: chords such as `u` play too.
const KEYS: [char; 20] = [
    'a', 'w', 's', 'e', 'd', 'f', 't', 'g', 'y', 'h', 'u', 'j', 'k', 'o', 'l', 'p', ';', '\'', 'ö',
    'ä',
];
/// The keys the random steps press and release: fewer, so that they meet.
const PLAYED: [char; 12] = ['a', 's', 'd', 'w', ';', 'ö', '\'', 'g', 'A', 'D', 'z', 'x'];
/// The MIDI keys: drum pads and the pitches of the song's notes.
const PITCHES: [u8; 6] = [36, 38, 42, 60, 64, 76];

#[derive(Debug, Clone, Copy)]
enum Step {
    Key(char, KeyPhase),
    Chord(&'static str),
    Command(&'static str),
    Midi([u8; 3]),
    /// Picks the n-th entry of the instrument picker.
    Swap(usize),
    FocusLost,
    Load,
    /// The audio thread runs for this many frames.
    Render(u16),
}

fn midi() -> impl Strategy<Value = Step> {
    let pitch = prop::sample::select(&PITCHES[..]);
    prop_oneof![
        6 => pitch.clone().prop_map(|p| Step::Midi([0x90, p, 100])),
        4 => pitch.prop_map(|p| Step::Midi([0x80, p, 0])),
        1 => Just(Step::Midi([0xB0, 123, 0])),
    ]
}

fn step() -> impl Strategy<Value = Step> {
    let chars = prop::sample::select(&PLAYED[..]);
    let phases = prop::sample::select(vec![KeyPhase::Press, KeyPhase::Repeat, KeyPhase::Release]);
    let chords = prop::sample::select(vec![
        "ctrl-k",
        "ctrl-k",
        "i",
        "i",
        "Q",
        "esc",
        "space",
        "space",
        "home",
        "P",
        "g",
        "u",
        "u",
        "ctrl-r",
        "1",
        "2",
        "2",
        "3",
        "4",
        "enter",
        "backspace",
        "right",
        "left",
        "up",
        "down",
        "v",
        "{",
        "}",
        ",",
        ".",
        "?",
        "ctrl-l",
        "T",
    ]);
    let commands = prop::sample::select(vec![
        "track", "deltrack", "newpat", "octave 3", "octave 5", "midi off", "midi on",
    ]);
    prop_oneof![
        8 => (chars, phases).prop_map(|(c, p)| Step::Key(c, p)),
        6 => chords.prop_map(Step::Chord),
        2 => commands.prop_map(Step::Command),
        5 => midi(),
        2 => (0usize..12).prop_map(Step::Swap),
        1 => Just(Step::FocusLost),
        1 => Just(Step::Load),
        4 => (1u16..12_000).prop_map(Step::Render),
    ]
}

/// Nothing audible is left below this.
const SILENT: f32 = 1e-3;
/// The longest that a sound of a preset rings without a key, in seconds.
const RING_OUT_S: usize = 15;

/// Two patterns with notes on the pitches the keys play, long and short, half
/// of them off the grid for `Q` to move.
fn song() -> Project {
    let mut app = start_app();
    let patterns: Vec<_> = app.project.patterns.iter().map(|p| p.id).collect();
    for pattern in patterns {
        for (i, pitch) in (0..).zip([60, 36, 64, 76, 38, 60, 42, 64]) {
            let start = i * 480 + (i % 2) * 70;
            let note = note(app.project.alloc_session_id(), start, 240 + i * 60, pitch);
            assert!(app.edit("Add note", Edit::AddNote { pattern, note }, None));
        }
    }
    app.project.clone()
}

struct Session {
    app: App,
    midi: Inputs,
    song: Project,
    now_ms: u64,
}

impl Session {
    fn new(releases: bool) -> Self {
        let song = song();
        let mut app = App::mirrored(song.clone());
        app.set_key_releases(releases);
        let mut midi = Inputs::default();
        let live = mirror(&mut app).handle.take_live().expect("the first take");
        midi.router.attach(live);
        app.supervise_midi(&mut midi);
        press(&mut app, "ctrl-k");
        Self {
            app,
            midi,
            song,
            now_ms: 0,
        }
    }

    /// Runs the audio thread for `frames` frames and returns the loudest
    /// sample.
    fn render(&mut self, frames: usize) -> f32 {
        let m = mirror(&mut self.app);
        let loudest = super::render(&mut m.engine, frames)
            .iter()
            .fold(0.0f32, |a, s| a.max(s.abs()));
        m.handle.collect_garbage();
        loudest
    }

    /// Closes whatever has the keys, and leaves piano or Insert mode on: an
    /// `esc` more would end it and release every key.
    fn close_overlays(&mut self) {
        let open = |app: &App| {
            app.ui.help.is_some()
                || app.ui.picker.is_some()
                || app.ui.entry.is_some()
                || app.ui.mode == Mode::Command
        };
        while open(&self.app) {
            press(&mut self.app, "esc");
        }
    }

    fn command(&mut self, text: &str) {
        self.close_overlays();
        type_command(&mut self.app, text);
    }

    fn swap(&mut self, entry: usize) {
        self.close_overlays();
        press(&mut self.app, "3");
        // As a click does: `p` is a note key in piano mode.
        self.app.dispatch(Action::PickerOpen);
        for _ in 0..entry {
            press(&mut self.app, "j");
        }
        press(&mut self.app, "enter");
    }

    /// A release arrives only while the app has the terminal report it.
    fn release(&mut self, c: char) {
        if self.app.wants_key_releases() && self.app.key_releases() == Some(true) {
            key(&mut self.app, c, KeyPhase::Release);
        }
    }

    fn run(&mut self, step: Step) {
        match step {
            Step::Key(c, KeyPhase::Release) => self.release(c),
            Step::Key(c, phase) => key(&mut self.app, c, phase),
            Step::Chord(chord) => press(&mut self.app, chord),
            Step::Command(text) => self.command(text),
            Step::Midi(message) => self.midi.router.feed(&message),
            Step::Swap(entry) => self.swap(entry),
            Step::FocusLost => self.app.release_keys(),
            Step::Load => self.app.load_project(self.song.clone(), None),
            Step::Render(frames) => {
                self.render(usize::from(frames));
            }
        }
        self.frame(20);
    }

    /// One frame of the frontend, `ms` later.
    fn frame(&mut self, ms: u64) {
        self.now_ms += ms;
        self.app.tick(self.now_ms);
        self.app.supervise_midi(&mut self.midi);
    }

    /// Lifts every key and lets the gates run out.
    fn lift_keys(&mut self) {
        for c in KEYS {
            self.release(c);
        }
        for pitch in PITCHES {
            self.midi.router.feed(&[0x80, pitch, 0]);
        }
        self.frame(60_000);
        settle(&mut self.app);
    }

    fn engine(&mut self) -> &Engine {
        &mirror(&mut self.app).engine
    }

    /// Takes every note out of the song, which may still be playing, and
    /// returns how loud the engine is once the last ones have died away.
    fn level_without_the_song(&mut self) -> f32 {
        let notes: Vec<_> = self
            .app
            .project
            .patterns
            .iter()
            .flat_map(|p| p.notes.iter().map(|n| (p.id, n.id)))
            .collect();
        for (pattern, id) in notes {
            let edit = Edit::RemoveNote { pattern, id };
            assert!(self.app.edit("Remove note", edit, None));
        }
        settle(&mut self.app);
        // A ride rings on after its key and through a change of the sound, and
        // a guitar's pedals raise its quiet end.
        for _ in 0..RING_OUT_S {
            if self.render(48_000) < SILENT {
                break;
            }
        }
        self.render(4800)
    }
}

/// The ride rings into the pedals of the guitar that takes its place.
#[test]
fn a_ride_under_a_guitars_pedals_dies_away() {
    let mut session = Session::new(false);
    session.swap(15);
    assert_eq!(session.app.view().patch_name, "Ride");
    session.run(Step::Midi([0x90, 36, 100]));
    session.run(Step::Render(1));
    session.swap(2);
    assert_eq!(session.app.view().patch_name, "Crunch Guitar");
    session.lift_keys();
    assert!(session.level_without_the_song() < SILENT);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn no_live_note_outlives_its_keys(
        releases in prop::bool::weighted(0.8),
        lift_while_typing in prop::bool::weighted(0.25),
        steps in prop::collection::vec(step(), 1..60),
    ) {
        let mut session = Session::new(releases);
        for step in steps {
            session.run(step);
        }
        if lift_while_typing {
            // The terminal then reports none of the releases.
            session.close_overlays();
            press(&mut session.app, ":");
        }
        session.lift_keys();
        for slot in 0..MAX_TRACKS {
            prop_assert_eq!(session.engine().held_pitches(slot), 0, "slot {}", slot);
        }
        check(&mut session.app);
        let level = session.level_without_the_song();
        prop_assert!(level < SILENT, "still sounding at {}", level);
        check(&mut session.app);
        prop_assert_eq!(mirror(&mut session.app).handle.shared.leaked_garbage(), 0);
    }
}
