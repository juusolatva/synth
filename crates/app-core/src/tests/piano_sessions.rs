//! Random piano sessions: whatever happens between the keys, no note sounds
//! once every key is up and the gates have run out.

use std::collections::BTreeSet;

use engine::Command;
use proptest::prelude::*;

use super::piano::key;
use super::{press, sent};
use crate::{App, KeyPhase, default_song};

#[derive(Debug, Clone, Copy)]
enum Step {
    Key(char, KeyPhase),
    Chord(&'static str),
    FocusLost,
    Wait,
}

fn step() -> impl Strategy<Value = Step> {
    let chars = prop::sample::select(vec!['a', 'A', 's', 'w', ';', ':', 'ö', '\'', '"', 'z', 'x']);
    let phases = prop::sample::select(vec![KeyPhase::Press, KeyPhase::Repeat, KeyPhase::Release]);
    let chords = prop::sample::select(vec![
        "ctrl-k", "esc", "?", ":", "enter", "space", "1", "2", "3", "4", "v", "}", "{", "ctrl-r",
        "right", "up", "R",
    ]);
    prop_oneof![
        6 => (chars, phases).prop_map(|(c, p)| Step::Key(c, p)),
        3 => chords.prop_map(Step::Chord),
        1 => Just(Step::FocusLost),
        1 => Just(Step::Wait),
    ]
}

/// The `(track, pitch)` still sounding after `commands`, as the engine hears
/// them: an off ends the pitch however often it started.
fn sounding(commands: &[Command]) -> BTreeSet<(u8, u8)> {
    let mut on = BTreeSet::new();
    for command in commands {
        match command {
            Command::NoteOn { track, pitch, .. } => {
                on.insert((*track, *pitch));
            }
            Command::NoteOff { track, pitch } => {
                on.remove(&(*track, *pitch));
            }
            Command::Panic => on.clear(),
            _ => {}
        }
    }
    on
}

fn run(app: &mut App, step: Step) {
    match step {
        Step::Key(c, phase) => key(app, c, phase),
        Step::Chord(chord) => press(app, chord),
        Step::FocusLost => app.release_keys(),
        Step::Wait => app.tick(app.now_ms + 400),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn no_note_outlives_its_keys(
        releases in any::<bool>(),
        steps in prop::collection::vec(step(), 1..60),
    ) {
        let mut app = App::recording(default_song());
        app.set_key_releases(releases);
        press(&mut app, "ctrl-k");
        for step in steps {
            run(&mut app, step);
        }
        for c in ['a', 's', 'w', ';', 'ö', '\''] {
            key(&mut app, c, KeyPhase::Release);
        }
        app.tick(app.now_ms + 60_000);
        prop_assert_eq!(sounding(sent(&app)), BTreeSet::new());
    }
}
