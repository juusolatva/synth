//! Notes that start at or past the pattern end are silent and block nothing.

use super::{app_with_notes, note, note_pitches, press, status};
use crate::{App, ClipNote};

/// A note on D4 (62) running over the pattern end, and a silent note on C4
/// (60) that starts exactly at the pattern end.
fn app_with_silent_note_on_c4() -> App {
    let length = app_with_notes(vec![], 80).edited_pattern().unwrap().length;
    let mut app = app_with_notes(
        vec![note(1, length - 240, 480, 62), note(2, length, 240, 60)],
        80,
    );
    app.ui.roll.cursor_tick = length - 240;
    app.ui.roll.cursor_pitch = 62;
    app
}

#[test]
fn a_note_past_the_pattern_end_does_not_block_a_move() {
    let mut app = app_with_silent_note_on_c4();
    press(&mut app, "shift-down");
    press(&mut app, "shift-down");
    assert_eq!(note_pitches(&app)[0].1, 60);
    assert_eq!(note_pitches(&app).len(), 2);
}

#[test]
fn a_note_past_the_pattern_end_does_not_block_a_paste() {
    let mut app = app_with_silent_note_on_c4();
    app.ui.roll.clipboard = vec![ClipNote {
        dt_ticks: 0,
        dpitch: 0,
        length_ticks: 480,
        velocity: 100,
        pitch: 0,
    }];
    app.ui.roll.cursor_pitch = 60;
    press(&mut app, "ctrl-p");
    assert_eq!(note_pitches(&app).len(), 3);
    assert!(
        status(&app).contains("Pasted 1, dropped 0"),
        "{}",
        status(&app)
    );
}
