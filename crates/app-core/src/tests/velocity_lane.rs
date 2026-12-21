//! The velocity lane: its view model, focus, note walking and velocity edits.

use super::{app_with_notes, note, press};
use crate::{Action, App, Keymap, Mode, Scope};

/// Notes on D4 (62) at 0, C4 (60) at 0, E4 (64) at 240 and C4 at 960, with
/// distinct velocities, in a roll 80 columns wide at 120 ticks per column and
/// a lane of three rows (24 eighths).
fn lane_app() -> App {
    let mut notes = vec![
        note(1, 0, 240, 62),
        note(2, 0, 240, 60),
        note(3, 240, 240, 64),
        note(4, 960, 240, 60),
    ];
    for (note, velocity) in notes.iter_mut().zip([127, 64, 32, 90]) {
        note.velocity = velocity;
    }
    let mut app = app_with_notes(notes, 80);
    app.set_viewport(crate::Viewport {
        roll_cols: 80,
        lane_rows: 3,
        ..crate::Viewport::default()
    });
    app
}

fn velocities(app: &App) -> Vec<(u64, u8)> {
    let mut v: Vec<_> = app
        .edited_pattern()
        .unwrap()
        .notes
        .iter()
        .map(|n| (n.id.0, n.velocity))
        .collect();
    v.sort_unstable();
    v
}

fn cursor(app: &App) -> (i64, u8) {
    (app.ui.roll.cursor_tick, app.ui.roll.cursor_pitch)
}

#[test]
fn lane_bars_show_max_velocity_per_column() {
    let app = lane_app();
    let lane = app.view().roll.lane;
    assert_eq!((lane.rows, lane.bars.len()), (3, 80));
    // Column 0 holds velocities 127 and 64: the loudest wins, full height.
    assert_eq!(lane.bars[0], 24);
    // 32 of 127 and 90 of 127 of 24 eighths, rounded.
    assert_eq!((lane.bars[2], lane.bars[8]), (6, 17));
    assert_eq!(lane.bars.iter().filter(|b| **b > 0).count(), 3);
    // At 480 ticks a column the notes at 0 and 240 share a column.
    let mut wide = lane_app();
    press(&mut wide, "Z");
    press(&mut wide, "Z");
    assert_eq!(wide.view().roll.ticks_per_col, 480);
    assert_eq!(wide.view().roll.lane.bars[0], 24);
}

#[test]
fn lane_bars_ignore_notes_past_the_pattern_end_and_a_missing_lane() {
    let mut app = lane_app();
    let length = app.edited_pattern().unwrap().length;
    app.project.patterns[0].notes.push(note(9, length, 240, 70));
    let lane = app.view().roll.lane;
    assert_eq!(lane.bars.iter().filter(|b| **b > 0).count(), 3);
    app.set_viewport(crate::Viewport::default());
    let none = app.view().roll.lane;
    assert_eq!((none.rows, none.bars.len()), (0, 0));
    assert!(none.selected_col.is_none());
}

#[test]
fn lane_focus_toggle_moves_cursor_to_notes() {
    let mut app = lane_app();
    // Above every note at tick 0: the next start in pattern order is E4.
    app.ui.roll.cursor_pitch = 70;
    assert!(!app.view().roll.lane.focused);
    press(&mut app, "t");
    assert!(app.view().roll.lane.focused);
    assert_eq!(
        cursor(&app),
        (240, 64),
        "the first note start after the cursor"
    );
    press(&mut app, "t");
    assert!(!app.view().roll.lane.focused);
    // No note after the cursor: the last one.
    app.ui.roll.cursor_tick = 1200;
    app.ui.roll.cursor_pitch = 100;
    press(&mut app, "t");
    assert_eq!(cursor(&app), (960, 60));
    press(&mut app, "esc");
    assert!(!app.ui.roll.lane_focus, "Esc gives the keys back");
    // On a note it does not move.
    app.ui.roll.cursor_tick = 240;
    app.ui.roll.cursor_pitch = 64;
    press(&mut app, "t");
    assert_eq!(cursor(&app), (240, 64));
}

#[test]
fn lane_focus_needs_a_pattern_and_a_screen_change_drops_it() {
    let mut app = lane_app();
    press(&mut app, "t");
    press(&mut app, "3");
    assert!(!app.ui.roll.lane_focus);
    let mut empty = app_with_notes(Vec::new(), 80);
    press(&mut empty, "t");
    assert!(
        empty.ui.roll.lane_focus,
        "an empty pattern still takes focus"
    );
    assert!(empty.view().status_message.unwrap().contains("No notes"));
}

#[test]
fn lane_prev_next_walks_note_starts_across_pitches() {
    let mut app = lane_app();
    app.ui.roll.cursor_pitch = 60;
    press(&mut app, "t");
    assert_eq!(cursor(&app), (0, 60));
    let mut walked = Vec::new();
    for _ in 0..3 {
        press(&mut app, "l");
        walked.push(cursor(&app));
    }
    assert_eq!(walked, [(0, 62), (240, 64), (960, 60)]);
    press(&mut app, "l");
    assert_eq!(cursor(&app), (960, 60), "stops at the last note");
    assert!(app.view().status_message.unwrap().contains("No more"));
    for expected in [(240, 64), (0, 62), (0, 60)] {
        press(&mut app, "h");
        assert_eq!(cursor(&app), expected);
    }
    press(&mut app, "h");
    assert_eq!(cursor(&app), (0, 60), "stops at the first note");
    // Inside a note the previous start is its own.
    app.ui.roll.cursor_tick = 1100;
    press(&mut app, "h");
    assert_eq!(cursor(&app), (960, 60));
}

#[test]
fn h_moves_cursor_not_note_in_lane_focus() {
    let mut app = lane_app();
    let before = app.edited_pattern().unwrap().notes.clone();
    app.ui.roll.cursor_tick = 960;
    app.ui.roll.cursor_pitch = 60;
    press(&mut app, "t");
    press(&mut app, "h");
    assert_eq!(cursor(&app), (240, 64));
    assert_eq!(app.edited_pattern().unwrap().notes, before);
    // Keys the lane does not bind reach the roll: `H` pages by a bar.
    press(&mut app, "H");
    assert_eq!(app.ui.roll.cursor_tick, 0);
    // Outside the lane `h` moves the cursor by a snap, not to a note start.
    press(&mut app, "t");
    press(&mut app, "l");
    assert_eq!(app.ui.roll.cursor_tick, 240);
}

#[test]
fn lane_scope_is_bound_and_only_active_in_focus() {
    let km = Keymap::default_keymap();
    for action in [
        Action::LaneFocusToggle,
        Action::LanePrevNote,
        Action::LaneNextNote,
        Action::LaneVelUp,
        Action::LaneVelDown,
        Action::LaneExit,
    ] {
        assert!(km.is_bound(action), "{action}");
    }
    assert_eq!(km.bindings(Mode::Normal, Scope::Lane).len(), 10);
    let mut app = lane_app();
    press(&mut app, "k");
    assert_eq!(app.ui.roll.cursor_pitch, 65, "k is a cursor key outside");
    assert_eq!(velocities(&app)[0].1, 127, "and edits nothing");
}

#[test]
fn lane_velocity_edit_coalesces_per_note() {
    let mut app = lane_app();
    app.ui.roll.cursor_tick = 240;
    app.ui.roll.cursor_pitch = 64;
    press(&mut app, "t");
    let steps = app.history.undo_len();
    app.set_now_ms(1000);
    for _ in 0..3 {
        press(&mut app, "k");
        app.set_now_ms(app.now_ms + 50);
    }
    assert_eq!(velocities(&app)[2], (3, 56));
    assert_eq!(app.history.undo_len(), steps + 1, "held keys are one step");
    // Another note starts another step.
    press(&mut app, "l");
    press(&mut app, "j");
    assert_eq!(velocities(&app)[3], (4, 82));
    assert_eq!(app.history.undo_len(), steps + 2);
    press(&mut app, "u");
    assert_eq!(velocities(&app)[3], (4, 90));
    assert_eq!(velocities(&app)[2], (3, 56), "the first step is intact");
    press(&mut app, "u");
    assert_eq!(velocities(&app)[2], (3, 32));
}

#[test]
fn lane_velocity_clamps_1_to_127() {
    let mut app = lane_app();
    app.ui.roll.cursor_tick = 240;
    app.ui.roll.cursor_pitch = 64;
    press(&mut app, "t");
    for _ in 0..30 {
        press(&mut app, "j");
    }
    assert_eq!(velocities(&app)[2], (3, 1));
    for _ in 0..30 {
        press(&mut app, "k");
    }
    assert_eq!(velocities(&app)[2], (3, 127));
    assert!(app.view().roll.lane.bars[2] == 24, "full height at 127");
}

#[test]
fn lane_and_bracket_velocity_make_same_edit() {
    let run = |keys: &[&str]| {
        let mut app = lane_app();
        app.ui.roll.cursor_tick = 960;
        app.ui.roll.cursor_pitch = 60;
        for key in keys {
            press(&mut app, key);
        }
        (
            app.project.patterns[0].notes.clone(),
            app.history.undo_len(),
        )
    };
    // `[` and `]` in the roll, `j` and `k` in the lane (entered with `t`,
    // which does not move the cursor off a note).
    let brackets = run(&["]", "]", "["]);
    let lane = run(&["t", "k", "k", "j"]);
    assert_eq!(brackets, lane);
    // The same through the actions and with a selection.
    let mut a = lane_app();
    let mut b = lane_app();
    for app in [&mut a, &mut b] {
        for key in ["v", "l", "l", "j", "j", "j", "j"] {
            press(app, key);
        }
    }
    a.dispatch(Action::StepVelocityDown);
    b.dispatch(Action::LaneVelDown);
    assert_eq!(a.project, b.project);
}

#[test]
fn lane_selected_note_is_marked() {
    let mut app = lane_app();
    app.ui.roll.cursor_pitch = 62;
    assert_eq!(app.view().roll.lane.selected_col, Some(0), "D4 at tick 0");
    app.ui.roll.cursor_tick = 240;
    app.ui.roll.cursor_pitch = 64;
    assert_eq!(app.view().roll.lane.selected_col, Some(2));
    app.ui.roll.cursor_pitch = 65;
    assert_eq!(app.view().roll.lane.selected_col, None, "no note under it");
    // A note that starts before the window is not marked.
    app.ui.roll.cursor_tick = 960;
    app.ui.roll.cursor_pitch = 60;
    app.ui.roll.scroll_tick = 1080;
    assert_eq!(app.view().roll.lane.selected_col, None);
    app.ui.roll.scroll_tick = 840;
    assert_eq!(app.view().roll.lane.selected_col, Some(1));
}
