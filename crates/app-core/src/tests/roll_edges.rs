//! Piano-roll corner cases: selection moves, undo coalescing, off-grid
//! cursors and bar paging.

use super::{app_with_notes, note, note_pitches, press};
use crate::{App, default_song};

#[test]
fn selection_move_never_picks_up_unselected_notes() {
    let mut app = app_with_notes(vec![note(1, 0, 240, 60), note(2, 240, 240, 60)], 80);
    app.ui.roll.cursor_pitch = 60;
    press(&mut app, "v");
    press(&mut app, "shift-right");
    press(&mut app, "shift-right");
    assert_eq!(
        note_pitches(&app),
        [(240, 60, 90), (480, 60, 90)],
        "only A moved, and B stayed"
    );
    let selected: Vec<bool> = app.view().roll.notes.iter().map(|n| n.selected).collect();
    assert_eq!(selected.iter().filter(|s| **s).count(), 1, "{selected:?}");
}

#[test]
fn undo_does_not_let_a_new_edit_join_an_older_step() {
    let mut app = app_with_notes(vec![note(1, 0, 240, 60)], 80);
    app.ui.roll.cursor_pitch = 60;
    app.set_now_ms(1000);
    press(&mut app, "]");
    app.set_now_ms(1100);
    press(&mut app, "shift-right");
    app.set_now_ms(1150);
    press(&mut app, "u");
    app.ui.roll.cursor_tick = 0;
    app.set_now_ms(1200);
    press(&mut app, "]");
    press(&mut app, "u");
    assert_eq!(
        note_pitches(&app),
        [(0, 60, 98)],
        "only the new edit is undone"
    );
}

#[test]
fn lane_jump_to_off_grid_note_then_steps_return_to_the_grid() {
    let mut app = app_with_notes(vec![note(1, 100, 100, 60)], 80);
    press(&mut app, "t");
    assert_eq!(app.ui.roll.cursor_tick, 100);
    press(&mut app, "t");
    assert_eq!(app.ui.roll.cursor_tick, 0, "lane exit floors to the grid");
    app.ui.roll.cursor_tick = 100;
    press(&mut app, "l");
    assert_eq!(app.ui.roll.cursor_tick % 240, 0);
    app.ui.roll.cursor_tick = 100;
    press(&mut app, "h");
    assert_eq!(app.ui.roll.cursor_tick, 0);
}

#[test]
fn bar_paging_in_seven_eighths_stays_on_the_grid() {
    let mut p = default_song();
    p.timing.time_signature = (7, 8);
    let mut app = App::with_project(p, None);
    for key in [",", ".", "."] {
        press(&mut app, key);
    }
    assert_eq!(
        app.ui.roll.snap_ticks(),
        320,
        "a 3360-tick bar is 10.5 snaps"
    );
    for key in ["L", "L", "H"] {
        press(&mut app, key);
        assert_eq!(app.ui.roll.cursor_tick % 320, 0, "{key}");
    }
}
