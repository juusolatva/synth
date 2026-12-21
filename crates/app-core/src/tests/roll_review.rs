//! Regressions found in review: held-edit undo keys, follow scrolling, lane
//! cursor handling and the cursor margin.

use super::{app_with_notes, note, press, render, running};
use crate::default_song;

/// `(id, velocity)` or `(id, length)` of the notes, by id.
fn pairs(app: &crate::App, f: fn(&project::model::Note) -> i64) -> Vec<(u64, i64)> {
    let mut v: Vec<_> = app
        .edited_pattern()
        .unwrap()
        .notes
        .iter()
        .map(|n| (n.id.0, f(n)))
        .collect();
    v.sort_unstable();
    v
}

#[test]
fn held_velocity_edit_is_one_undo_step_when_one_note_hits_the_limit() {
    let mut a = note(1, 0, 240, 60);
    let mut b = note(2, 240, 240, 60);
    (a.velocity, b.velocity) = (120, 80);
    let mut app = app_with_notes(vec![a, b], 80);
    app.ui.roll.cursor_pitch = 60;
    press(&mut app, "v");
    press(&mut app, "l");
    app.set_now_ms(1000);
    let steps = app.history.undo_len();
    press(&mut app, "]");
    app.set_now_ms(1050);
    press(&mut app, "]");
    assert_eq!(pairs(&app, |n| n.velocity.into()), [(1, 127), (2, 96)]);
    assert_eq!(app.history.undo_len(), steps + 1);
    press(&mut app, "u");
    assert_eq!(pairs(&app, |n| n.velocity.into()), [(1, 120), (2, 80)]);
}

#[test]
fn held_length_edit_is_one_undo_step_when_one_note_is_blocked() {
    // Note 1 has room for one snap before note 2's pitch-mate at 480.
    let mut app = app_with_notes(vec![note(1, 0, 240, 60), note(2, 480, 240, 60)], 80);
    app.ui.roll.cursor_pitch = 60;
    press(&mut app, "v");
    press(&mut app, "l");
    press(&mut app, "l");
    app.set_now_ms(1000);
    let steps = app.history.undo_len();
    press(&mut app, ">");
    app.set_now_ms(1050);
    press(&mut app, ">");
    assert_eq!(pairs(&app, |n| n.length), [(1, 480), (2, 720)]);
    assert_eq!(app.history.undo_len(), steps + 1);
    press(&mut app, "u");
    assert_eq!(pairs(&app, |n| n.length), [(1, 240), (2, 240)]);
}

#[test]
fn follow_page_survives_an_unchanged_viewport_report() {
    let (mut app, mut engine) = running(default_song());
    let viewport = crate::Viewport {
        roll_cols: 20,
        ..crate::Viewport::default()
    };
    app.set_viewport(viewport);
    assert!(app.ui.follow);
    press(&mut app, "space");
    render(&mut engine, 3 * 24_000); // three beats: tick ~2880, window 2400
    app.tick(16);
    let scroll = app.ui.roll.scroll_tick;
    assert_eq!(scroll, 2400, "follow flipped to the playhead's page");
    app.set_viewport(viewport);
    assert_eq!(app.ui.roll.scroll_tick, scroll, "the frame did not undo it");
}

#[test]
fn a_resize_still_keeps_the_cursor_visible() {
    let mut app = app_with_notes(Vec::new(), 80);
    app.ui.roll.cursor_tick = 7200;
    app.set_viewport(crate::Viewport {
        roll_cols: 20,
        ..crate::Viewport::default()
    });
    assert!(app.ui.roll.scroll_tick > 0);
}

#[test]
fn lane_edits_keep_an_off_grid_note_start_past_the_last_snap_boundary() {
    let mut app = app_with_notes(vec![note(1, 15300, 60, 60)], 80);
    press(&mut app, "t");
    assert_eq!(app.ui.roll.cursor_tick, 15300);
    press(&mut app, "k");
    press(&mut app, "k");
    assert_eq!(app.ui.roll.cursor_tick, 15300);
    assert_eq!(pairs(&app, |n| n.velocity.into()), [(1, 106)]);
}

#[test]
fn leaving_the_lane_by_command_line_or_screen_change_snaps_the_cursor() {
    for key in [":", "3"] {
        let mut app = app_with_notes(vec![note(1, 100, 100, 60)], 80);
        press(&mut app, "t");
        assert_eq!(app.ui.roll.cursor_tick, 100);
        press(&mut app, key);
        assert!(!app.ui.roll.lane_focus, "{key}");
        assert_eq!(app.ui.roll.cursor_tick, 0, "{key}");
        press(&mut app, "esc");
        assert_eq!(app.ui.roll.cursor_tick, 0, "{key}");
    }
}

#[test]
fn a_snap_finer_than_a_column_keeps_one_column_of_context() {
    let mut app = app_with_notes(Vec::new(), 20);
    while app.ui.roll.snap_ticks() >= app.ui.roll.ticks_per_col() {
        assert!(app.ui.roll.step_snap(true));
    }
    app.ui.roll.cursor_tick = 120 * 40;
    app.ensure_cursor_visible();
    let col = (app.ui.roll.cursor_tick - app.ui.roll.scroll_tick) / app.ui.roll.ticks_per_col();
    assert!(col <= 18, "column {col} of 20 is on the edge");
}
