//! The engine mirror driven from the Mixer screen's keys (M12 S9): a fixed
//! walk that emits every edit the screen can, and a random key script. After
//! every step the engine built from the commands equals one built from the
//! project.

use std::collections::BTreeSet;

use proptest::prelude::*;

use super::lane_actions::seed_lanes;
use super::mirror::{check, mirror, start_app};
use super::{press, type_command};
use crate::App;

/// The script step that waits until a turned knob is let go.
const WAIT: &str = "wait";

/// One step of a script: a key chord, [`WAIT`], or `:` and a command line.
fn step(app: &mut App, what: &str) {
    if what == WAIT {
        return app.tick(app.now_ms + 1_200);
    }
    match what.strip_prefix(':') {
        Some(command) => {
            press(app, "esc");
            type_command(app, command);
        }
        None => press(app, what),
    }
}

fn run(app: &mut App, steps: &[&str]) {
    for what in steps {
        step(app, what);
        check(app);
    }
}

/// The Mixer on a second track, with a return.
fn mixer_start() -> App {
    let mut app = start_app();
    type_command(&mut app, "track");
    run(&mut app, &["4", "R"]);
    app
}

/// Every undo step's label, newest first, undoing all of them (the engine
/// follows each).
fn labels_by_undoing(app: &mut App) -> BTreeSet<String> {
    let mut labels = BTreeSet::new();
    while let Some(label) = app.history.undo_label().map(str::to_owned) {
        labels.insert(label);
        press(app, "u");
        check(app);
    }
    labels
}

/// The walk: level edits, inserts, sends, the master and the return, commands.
const WALK: &[&str] = &[
    // Level edits on track 2.
    "h",
    "j",
    "shift-down",
    "H",
    "shift-left",
    "p",
    "-",
    "=",
    "0",
    "m",
    "m",
    "s",
    "s",
    "o",
    "o",
    // Inserts: add, move, bypass, key, edit, remove.
    "a",
    "enter",
    "a",
    "j",
    "j",
    "enter",
    "a",
    "j",
    "j",
    "j",
    "j",
    "enter",
    "J",
    "<",
    ">",
    "b",
    "b",
    "k",
    "S",
    "j",
    "j",
    "enter",
    "e",
    "l",
    "l",
    "H",
    "j",
    "L",
    "0",
    "enter",
    "-",
    "2",
    "0",
    "enter",
    "b",
    "esc",
    "x",
    // Sends: add, level, tap, remove.
    "J",
    "a",
    "enter",
    "L",
    "H",
    "shift-up",
    "0",
    "p",
    "p",
    "x",
    "a",
    "enter",
    "K",
    "K",
    // The master and the return.
    "l",
    "l",
    "l",
    "a",
    "enter",
    "a",
    "j",
    "j",
    "enter",
    "J",
    "b",
    "e",
    "l",
    "esc",
    "h",
    "a",
    "j",
    "j",
    "j",
    "enter",
    "m",
    "-",
    // Commands.
    ":returnname Hall",
    ":panlaw -6",
    ":return Spring",
    ":delreturn",
    "x",
];

/// Undo-step labels the walk must have produced.
const WANTED_LABELS: &[&str] = &[
    "Fader",
    "Pan",
    "Trim",
    "Mute",
    "Solo",
    "Output",
    "Key-only output",
    "Add EQ",
    "Add Compressor",
    "Add Delay",
    "Remove insert",
    "Move insert",
    "Bypass",
    "Enable",
    "Sidechain",
    "Add send",
    "Send level",
    "Send pre",
    "Send post",
    "Remove send",
    "New return",
    "Delete return",
    "Rename return",
    "Pan law",
];

#[test]
fn every_ui_edit_appears_in_a_mirror_run() {
    let mut app = mixer_start();
    run(&mut app, WALK);
    let labels = labels_by_undoing(&mut app);
    for wanted in WANTED_LABELS {
        assert!(labels.contains(*wanted), "no {wanted:?} step in {labels:?}");
    }
    assert!(
        labels
            .iter()
            .any(|l| l.starts_with("Threshold") || l.starts_with("Ratio")),
        "an editor parameter step: {labels:?}"
    );
    assert_eq!(mirror(&mut app).handle.shared.leaked_garbage(), 0);
}

#[test]
fn redo_walk_after_the_mixer_script_matches_the_engine() {
    let mut app = mixer_start();
    run(
        &mut app,
        &[
            "h",
            "a",
            "j",
            "j",
            "enter",
            "J",
            "S",
            "j",
            "enter",
            "R",
            ":panlaw 0",
        ],
    );
    let end = app.project.clone();
    labels_by_undoing(&mut app);
    while app.history.redo_label().is_some() {
        press(&mut app, "ctrl-r");
        check(&mut app);
    }
    assert_eq!(app.project, end);
}

/// The keys of the random script: every Mixer binding, the picker and entry
/// keys, history, a few typed characters and the transport.
const KEYS: [&str; 45] = [
    "h",
    "l",
    "J",
    "K",
    "j",
    "k",
    "shift-down",
    "shift-up",
    "H",
    "L",
    "shift-left",
    "shift-right",
    "0",
    "p",
    "-",
    "=",
    "m",
    "s",
    "o",
    "a",
    "ctrl-a",
    "enter",
    "x",
    "backspace",
    "b",
    "<",
    ">",
    "e",
    "S",
    "R",
    "c",
    "C",
    "esc",
    "u",
    "ctrl-r",
    "1",
    "2",
    ".",
    "5",
    "4",
    "j",
    "l",
    "enter",
    "H",
    "space",
];

/// Commands that change the mixer.
const COMMANDS: [&str; 6] = [
    ":return",
    ":return Plate",
    ":delreturn",
    ":returnname Echo",
    ":panlaw -4.5",
    ":panlaw 0",
];

fn script_step() -> impl Strategy<Value = &'static str> {
    prop_oneof![
        12 => prop::sample::select(KEYS.to_vec()),
        // Turned knobs are let go only while the song plays.
        4 => prop::sample::select(vec!["j", "k", "L", "H"]),
        1 => prop::sample::select(COMMANDS.to_vec()),
        1 => Just("space"),
        2 => Just(WAIT),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn mirror_mixer_screen_script(steps in prop::collection::vec(script_step(), 1..60)) {
        let mut app = start_app();
        type_command(&mut app, "track");
        run(&mut app, &["4", "R", "a", "enter"]);
        seed_lanes(&mut app);
        check(&mut app);
        // Back on the track's strip, the song playing.
        run(&mut app, &["h", "space"]);
        run(&mut app, &steps);
        press(&mut app, "esc");
        prop_assert!(app.outbox.is_empty());
        prop_assert_eq!(mirror(&mut app).handle.shared.leaked_garbage(), 0);
    }
}
