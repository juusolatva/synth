//! The arrangement's clip edits against the engine mirror: after any sequence
//! of Arrangement keys the engine's score equals a from-scratch compile.

use proptest::prelude::*;

use super::lane_actions::seed_lanes;
use super::mirror::{check, start_app};
use super::press;

/// Keys of the Arrangement: cursor, clips, tracks, loop and a way back and forth.
const KEYS: [&str; 34] = [
    "1", "2", "h", "l", "H", "L", "j", "k", "n", "N", "i", "x", "d", "c", "S", "<", ">", "J", "K",
    "+", "-", "m", "T", "[", "]", "g", ",", ".", "u", "ctrl-r", "ctrl-l", "{", "}", "enter",
];

fn key() -> impl Strategy<Value = &'static str> {
    prop::sample::select(KEYS.to_vec())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn clip_ops_mirror_matches_full_compile(keys in prop::collection::vec(key(), 1..80)) {
        let mut app = start_app();
        seed_lanes(&mut app);
        press(&mut app, "1");
        for k in keys {
            press(&mut app, k);
            app.set_now_ms(app.now_ms + 700);
            check(&mut app);
        }
    }
}
