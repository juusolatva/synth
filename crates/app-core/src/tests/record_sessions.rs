//! Random sessions of recording against a real engine: MIDI bytes, takes,
//! undo, the transport, edits, loads and lost devices. Afterwards no note may
//! be held, and the engine has what a fresh build of the project has.

use engine::StreamErrorCode;
use project::ids::MAX_TRACKS;
use project::validate::validate_and_normalize;
use proptest::prelude::*;

use super::mirror::compare;
use super::record::{Studio, empty_loop};
use super::{press, type_command};
use crate::Mode;

const PITCHES: [u8; 5] = [36, 38, 60, 64, 67];

#[derive(Debug, Clone, Copy)]
enum Step {
    Midi([u8; 3]),
    /// A key down, held for so many frames, and up again.
    Hit(u8, u16),
    Chord(&'static str),
    Command(&'static str),
    Lost,
    /// Frames of the frontend, a millisecond of audio each.
    Run(u16),
}

fn step() -> impl Strategy<Value = Step> {
    let pitch = prop::sample::select(&PITCHES[..]);
    let chords = prop::sample::select(vec![
        "r", "r", "r", "space", "home", "u", "u", "ctrl-r", "ctrl-l", "enter", "1", "2", "up",
        "down", "right", "d", "x", "P", "g", "ctrl-t",
    ]);
    let commands = prop::sample::select(vec![
        "new!",
        "track",
        "deltrack",
        "bpm 97",
        "bpm 180",
        "bars 2",
        "recq on",
        "recq off",
        "countin 0",
        "countin 1",
        "latency 40",
    ]);
    prop_oneof![
        12 => (pitch.clone(), 1u16..900).prop_map(|(p, ms)| Step::Hit(p, ms)),
        3 => pitch.clone().prop_map(|p| Step::Midi([0x90, p, 100])),
        2 => pitch.prop_map(|p| Step::Midi([0x80, p, 0])),
        8 => chords.prop_map(Step::Chord),
        2 => commands.prop_map(Step::Command),
        1 => Just(Step::Lost),
        6 => (1u16..2500).prop_map(Step::Run),
    ]
}

fn run(s: &mut Studio, step: Step) {
    let app = &mut s.rig.app;
    match step {
        Step::Midi(message) => s.midi.router.feed(&message),
        Step::Hit(pitch, ms) => {
            s.midi.router.feed(&[0x90, pitch, 100]);
            s.run(u64::from(ms));
            s.midi.router.feed(&[0x80, pitch, 0]);
        }
        Step::Chord(chord) => press(app, chord),
        Step::Command(text) => type_command(app, text),
        Step::Lost if s.rig.is_running() => s
            .rig
            .shared()
            .set_stream_error(StreamErrorCode::DeviceNotAvailable),
        Step::Lost => {}
        Step::Run(ms) => s.run(u64::from(ms)),
    }
    // A picker or command line left open would swallow what follows.
    while s.rig.app.ui.picker.is_some() || s.rig.app.ui.mode == Mode::Command {
        press(&mut s.rig.app, "esc");
    }
    s.run(3);
}

/// Every note is inside validation's limits, so nothing was written that a
/// load would change.
fn check_song(s: &Studio) -> Result<(), TestCaseError> {
    let mut checked = s.rig.app.project.clone();
    prop_assert_eq!(validate_and_normalize(&mut checked), Ok(()));
    prop_assert_eq!(&checked, &s.rig.app.project);
    Ok(())
}

/// Takes of a session, the keys and the transport then at rest.
fn session(steps: &[Step]) -> Studio {
    let mut s = Studio::with_defaults(empty_loop());
    type_command(&mut s.rig.app, "countin 0");
    press(&mut s.rig.app, "r");
    s.run(5);
    for &step in steps {
        run(&mut s, step);
    }
    for pitch in PITCHES {
        s.midi.router.feed(&[0x80, pitch, 0]);
    }
    s.run(10);
    if s.rig.app.view().transport.recording {
        press(&mut s.rig.app, "r");
    }
    s.run(6000);
    s
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn takes_leave_nothing_held_and_the_engine_in_step(
        steps in prop::collection::vec(step(), 1..40),
    ) {
        let mut s = session(&steps);
        prop_assert!(s.rig.is_running());
        prop_assert!(!s.rig.app.view().transport.recording);
        check_song(&s)?;
        eprintln!("COUNT");
        let engine = s.rig.fake.engine.as_ref().unwrap();
        for slot in 0..MAX_TRACKS {
            prop_assert_eq!(engine.held_pitches(slot), 0, "slot {}", slot);
        }
        compare(&s.rig.app, engine);
        // Every step can be taken back and put again.
        let end = s.rig.app.project.clone();
        let mut undone = 0;
        while s.rig.app.history.undo_len() > 0 {
            press(&mut s.rig.app, "u");
            prop_assert!(!s.rig.app.status_is_error());
            undone += 1;
        }
        for _ in 0..undone {
            press(&mut s.rig.app, "ctrl-r");
        }
        prop_assert_eq!(&s.rig.app.project.patterns, &end.patterns);
        prop_assert_eq!(&s.rig.app.project.tracks, &end.tracks);
        s.run(10);
        compare(&s.rig.app, s.rig.fake.engine.as_ref().unwrap());
    }
}
