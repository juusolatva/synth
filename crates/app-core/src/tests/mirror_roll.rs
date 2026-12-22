//! The piano roll's edits against the engine mirror: after any sequence of
//! roll keys the engine's score equals a from-scratch compile.

use proptest::prelude::*;

use super::mirror::{check, start_app};
use super::press;

/// Keys of the roll: cursor, notes, length, move, selection, clipboard, snap.
const KEYS: [&str; 31] = [
    "enter",
    "x",
    "h",
    "l",
    "j",
    "k",
    "H",
    "L",
    "J",
    "K",
    "<",
    ">",
    "[",
    "]",
    ",",
    ".",
    "z",
    "Z",
    "shift-left",
    "shift-right",
    "shift-up",
    "shift-down",
    "v",
    "y",
    "ctrl-p",
    "esc",
    "u",
    "ctrl-r",
    "}",
    "{",
    "t",
];

fn key() -> impl Strategy<Value = &'static str> {
    prop::sample::select(KEYS.to_vec())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn roll_edits_mirror_matches_full_compile(keys in prop::collection::vec(key(), 1..80)) {
        let mut app = start_app();
        for k in keys {
            press(&mut app, k);
            app.set_now_ms(app.now_ms + 700);
            check(&mut app);
        }
    }
}

/// Pointer drags of the roll keep the engine's score equal to a full
/// compile: a move, a resize, a cancelled drag, and the undo of each.
#[test]
fn roll_pointer_drags_mirror_matches_full_compile() {
    use super::pointer_arr::{down, drag, gesture, up};
    use super::pointer_roll::{cell, set_roll_body};

    let mut app = start_app();
    press(&mut app, "2");
    set_roll_body(&mut app, super::hit::body_of(100, 30));
    press(&mut app, "enter");
    check(&mut app);
    let from = cell(&app, 0, app.ui.roll.cursor_pitch);
    gesture(&mut app, from, &[(from.0 + 4, from.1 - 1)]);
    assert_eq!(app.edited_pattern().unwrap().notes[0].start, 480);
    check(&mut app);
    // Resize from the new last cell is a move or a resize depending on the
    // width; either way the mirror follows.
    let end = (from.0 + 4 + 1, from.1 - 1);
    gesture(&mut app, end, &[(end.0 + 2, end.1)]);
    check(&mut app);
    down(&mut app, (from.0 + 4, from.1 - 1));
    drag(&mut app, (from.0 + 8, from.1 - 1));
    press(&mut app, "esc");
    check(&mut app);
    up(&mut app, (from.0 + 8, from.1 - 1));
    for _ in 0..3 {
        press(&mut app, "u");
        check(&mut app);
    }
}
