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
