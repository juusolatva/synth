//! The mirror property of lane editing through the panel's own keys: after any
//! sequence of them a real engine fed through the outbox has the project's
//! score, and drives every lane no turned knob holds.

use proptest::prelude::*;

use super::lane_actions::{LaneAction, lane_action, lane_edit, seed_lanes};
use super::mirror::{check, rich_app};
use super::press;
use crate::App;

#[derive(Debug, Clone)]
enum Op {
    Key(&'static str),
    /// Time passes: ends a held key's undo step, lets a turned knob go.
    Wait,
    /// A knob turned on a parameter that may have a lane.
    Turn(LaneAction),
}

/// The panel's keys, those that edit more often; then what else can happen
/// while it is open.
const KEYS: [&str; 38] = [
    "k", "j", "K", "J", "n", "x", "<", ">", "c", "l", "h", "w", "b", "k", "j", "n", "<", ">",
    "enter", "1", "-", "m", "X", "a", "up", "down", "{", "}", ".", ",", "A", "u", "u", "ctrl-r",
    "space", "esc", "4", "3",
];

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        20 => prop::sample::select(&KEYS[..]).prop_map(Op::Key),
        // Ends a typed entry or confirms the picker.
        2 => Just(Op::Key("enter")),
        1 => Just(Op::Key("1")),
        1 => Just(Op::Wait),
        1 => lane_action().prop_map(Op::Turn),
    ]
}

/// A mirrored app with lanes of every kind and the panel focused.
fn panel_app() -> App {
    let mut app = rich_app();
    seed_lanes(&mut app);
    press(&mut app, "1");
    press(&mut app, "A");
    app
}

fn step(app: &mut App, op: &Op, now: &mut u64) {
    match op {
        Op::Key(key) => press(app, key),
        Op::Wait => {
            *now += 1_200;
            app.tick(*now);
        }
        Op::Turn(action) => {
            if let Some(edit) = lane_edit(&app.project, *action) {
                let _ = app.edit("Turn", edit, None);
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn lanes_edited_by_keys_are_mirrored(ops in prop::collection::vec(op(), 1..60)) {
        let mut app = panel_app();
        let mut now = 1000u64;
        for op in &ops {
            step(&mut app, op, &mut now);
            check(&mut app);
        }
    }
}

/// The keys of the property above do change the lanes from where it starts.
#[test]
fn each_editing_key_changes_the_lanes_of_the_mirrored_app() {
    let runs: [&[&str]; 10] = [
        &["k"],
        &["J"],
        &["l", "n"],
        &["x"],
        &[">"],
        &["c"],
        &["enter", "1", "enter"],
        &["m"],
        &["X"],
        // The picker, up to a parameter without a lane.
        &["a", "down", "down", "enter"],
    ];
    for keys in runs {
        let mut app = panel_app();
        check(&mut app);
        let before = app.project.clone();
        for key in keys {
            press(&mut app, key);
        }
        assert_ne!(app.project, before, "{keys:?}: {:?}", app.ui.status);
        check(&mut app);
        press(&mut app, "u");
        check(&mut app);
        assert_eq!(app.project.tracks, before.tracks, "{keys:?} undone");
    }
}
