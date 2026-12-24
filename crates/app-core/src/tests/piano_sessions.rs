//! Random piano sessions: whatever happens between the keys, no note sounds
//! once every key is up and the gates have run out.

use std::collections::BTreeSet;
use std::path::Path;

use engine::Command;
use proptest::prelude::*;

use super::piano::key;
use super::{cleanup, press, sent, temp_path};
use crate::command_line::{CommandLine, parse};
use crate::{App, KeyPhase, Mode, default_song};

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

/// The keys can spell `:w` and a file name, which would land in the crate's
/// directory: a command that names a file it writes is given one in `dir`
/// instead.
fn keep_writes_in(app: &mut App, dir: &Path) {
    if app.ui.mode != Mode::Command {
        return;
    }
    let line = match parse(&app.ui.command_line) {
        Ok(Some(CommandLine::Write {
            path: Some(_),
            force,
        })) => {
            let bang = if force { "!" } else { "" };
            format!("w{bang} {}", dir.join("typed.song.ron").display())
        }
        Ok(Some(CommandLine::Export(request))) if request.path.is_some() => {
            format!("export {}", dir.join("typed.wav").display())
        }
        _ => return,
    };
    app.ui.command_line = line;
}

/// Runs `step`; a file it writes by name goes into `dir`.
fn run(app: &mut App, step: Step, dir: &Path) {
    match step {
        Step::Key(c, phase) => key(app, c, phase),
        Step::Chord(chord) => {
            if chord == "enter" {
                keep_writes_in(app, dir);
            }
            press(app, chord);
        }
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
        let scratch = temp_path("piano-sessions");
        for step in steps {
            run(&mut app, step, scratch.parent().unwrap());
        }
        app.join_export();
        cleanup(&scratch);
        for c in ['a', 's', 'w', ';', 'ö', '\''] {
            key(&mut app, c, KeyPhase::Release);
        }
        app.tick(app.now_ms + 60_000);
        prop_assert_eq!(sounding(sent(&app)), BTreeSet::new());
    }
}

#[test]
fn a_typed_file_name_is_written_into_the_sessions_directory() {
    let scratch = temp_path("piano-sessions-typed");
    let dir = scratch.parent().unwrap();
    let mut app = App::recording(default_song());
    for (typed, written) in [
        ("w a;w", "typed.song.ron"),
        ("w! ..", "typed.song.ron"),
        ("export a.wav", "typed.wav"),
        ("export! loop ö", "typed.wav"),
    ] {
        press(&mut app, ":");
        for c in typed.chars() {
            app.dispatch_key(crate::KeyChord::char(c));
        }
        keep_writes_in(&mut app, dir);
        let line = &app.ui.command_line;
        assert!(
            line.ends_with(&dir.join(written).display().to_string()),
            "{line}"
        );
        press(&mut app, "esc");
    }
    // The session's own `enter` goes through the same.
    press(&mut app, ":");
    for c in "w a;w".chars() {
        app.dispatch_key(crate::KeyChord::char(c));
    }
    run(&mut app, Step::Chord("enter"), dir);
    assert!(dir.join("typed.song.ron").exists());
    assert!(!Path::new("a;w").exists());
    cleanup(&scratch);
}
