//! The drum grid's corners: longer hits in the way of a move or paste, the
//! scroll and cursor a synth track gets back, and presses that edit nothing.

use project::ids::PatternId;
use project::timing::Tick;

use super::drum_grid::{cell, drum_app};
use super::kit_ops::choose;
use super::pointer_roll::{PLAIN, click, notes_of};
use super::{note, press, status, type_command};
use crate::snap::ROLL_ZOOMS_TICKS_PER_COL;
use crate::{Action, App, Button, Pointer, PointerKind, Wheel};

const KICK: u8 = 36;
const SNARE: u8 = 38;
const CLOSED: u8 = 42;
const OPEN: u8 = 46;

/// `(start, length, pitch)` of the notes, in order of start and pitch.
fn all(app: &App) -> Vec<(Tick, Tick, u8)> {
    let mut all = notes_of(app);
    all.sort_unstable_by_key(|n| (n.0, n.2));
    all
}

fn put_cursor(app: &mut App, tick: Tick, pitch: u8) {
    app.ui.roll.cursor_tick = tick;
    app.ui.roll.cursor_pitch = pitch;
}

/// Two closed hats entered as eighths, then the grid back at sixteenths.
fn eighth_hats() -> App {
    let mut app = drum_app(vec![]);
    press(&mut app, ".");
    press(&mut app, ".");
    assert_eq!(app.ui.roll.snap_ticks(), 480);
    put_cursor(&mut app, 0, CLOSED);
    press(&mut app, "enter");
    put_cursor(&mut app, 480, CLOSED);
    press(&mut app, "enter");
    press(&mut app, ",");
    press(&mut app, ",");
    assert_eq!(app.ui.roll.snap_ticks(), 240);
    app
}

#[test]
fn a_hit_moves_into_a_step_that_only_a_longer_hit_reaches_into() {
    let mut app = eighth_hats();
    let before = all(&app);
    let steps = app.history.undo_len();
    put_cursor(&mut app, 0, CLOSED);
    press(&mut app, "shift-right");
    assert_eq!(all(&app), [(240, 240, CLOSED), (480, 480, CLOSED)]);
    assert_eq!(app.history.undo_len(), steps + 1);
    press(&mut app, "u");
    assert_eq!(all(&app), before);
}

#[test]
fn a_move_onto_a_hit_is_still_blocked() {
    let mut app = eighth_hats();
    let before = all(&app);
    put_cursor(&mut app, 0, CLOSED);
    press(&mut app, "shift-right");
    press(&mut app, "shift-right");
    assert_eq!(status(&app), "Note blocked");
    assert_eq!(all(&app), [(240, 240, CLOSED), before[1]]);

    // A hit off the grid in the target step is in the way too.
    let mut app = drum_app(vec![note(1, 0, 240, KICK), note(2, 300, 60, KICK)]);
    put_cursor(&mut app, 0, KICK);
    press(&mut app, "shift-right");
    assert_eq!(status(&app), "Note blocked");
}

/// Two short kicks, the second off the grid at sixteenths, and a short snare
/// beside the first: hits that share no time but would share a step.
fn short_hits() -> App {
    let app = drum_app(vec![
        note(1, 0, 60, KICK),
        note(2, 360, 60, KICK),
        note(3, 120, 60, SNARE),
    ]);
    assert_eq!(app.ui.roll.snap_ticks(), 240);
    app
}

#[test]
fn a_move_never_puts_a_second_hit_in_a_step() {
    for (tick, key) in [(240, "shift-left"), (0, "shift-right"), (0, "shift-up")] {
        let mut app = short_hits();
        let before = all(&app);
        put_cursor(&mut app, tick, KICK);
        press(&mut app, key);
        assert_eq!(status(&app), "Note blocked", "{key}");
        assert_eq!(all(&app), before, "{key}");
        assert_eq!(app.history.undo_len(), 0, "{key}");
    }
}

#[test]
fn a_paste_never_puts_a_second_hit_in_a_step() {
    let mut app = short_hits();
    let before = all(&app);
    put_cursor(&mut app, 240, KICK);
    press(&mut app, "v");
    press(&mut app, "y");
    put_cursor(&mut app, 0, KICK);
    press(&mut app, "ctrl-p");
    assert_eq!(status(&app), "Pasted 0, dropped 1");
    assert_eq!(all(&app), before);
}

#[test]
fn hits_that_share_a_step_move_and_paste_together() {
    let mut app = drum_app(vec![note(1, 0, 60, KICK), note(2, 120, 60, KICK)]);
    put_cursor(&mut app, 0, KICK);
    press(&mut app, "v");
    press(&mut app, "y");
    put_cursor(&mut app, 480, KICK);
    press(&mut app, "ctrl-p");
    assert_eq!(status(&app), "Pasted 2, dropped 0");
    put_cursor(&mut app, 0, KICK);
    press(&mut app, "v");
    press(&mut app, "shift-right");
    let starts: Vec<Tick> = all(&app).iter().map(|n| n.0).collect();
    assert_eq!(starts, [240, 360, 480, 600]);
}

#[test]
fn a_hit_moved_to_another_pad_cuts_the_longer_hit_there() {
    let mut app = drum_app(vec![note(1, 0, 960, OPEN), note(2, 480, 240, 44)]);
    put_cursor(&mut app, 480, CLOSED);
    press(&mut app, "enter");
    press(&mut app, "shift-up");
    assert_eq!(
        all(&app),
        [(0, 480, OPEN), (480, 240, 44), (480, 240, OPEN)]
    );
}

#[test]
fn a_pasted_hit_cuts_the_longer_hit_before_it() {
    let mut app = eighth_hats();
    let before = all(&app);
    put_cursor(&mut app, 480, CLOSED);
    press(&mut app, "v");
    press(&mut app, "y");
    put_cursor(&mut app, 240, CLOSED);
    press(&mut app, "ctrl-p");
    assert_eq!(status(&app), "Pasted 1, dropped 0");
    assert_eq!(
        all(&app),
        [(0, 240, CLOSED), (240, 240, CLOSED), (480, 480, CLOSED)]
    );
    press(&mut app, "u");
    assert_eq!(all(&app), before);
}

#[test]
fn a_synth_track_gets_its_cursor_pitch_back() {
    let mut app = App::recording(crate::default_song());
    press(&mut app, "k");
    let pitch = app.ui.roll.cursor_pitch;
    let top = app.ui.roll.pitch_top;
    choose(&mut app, "Drum Kit");
    press(&mut app, "k");
    assert_ne!(app.ui.roll.cursor_pitch, pitch);
    choose(&mut app, "Synth track");
    let roll = app.view().roll;
    assert_eq!((roll.cursor.pitch, app.ui.roll.pitch_top), (pitch, top));
    assert!(roll.row_list.iter().any(|r| r.pitch == pitch));
}

#[test]
fn the_pads_never_move_the_piano_rolls_scroll() {
    let mut app = drum_app(vec![note(1, 0, 240, KICK)]);
    // Nowhere a scroll, reveal or centre over the pads would leave it.
    app.ui.roll.pitch_top = 100;
    for wheel in [Wheel::Down, Wheel::Up] {
        app.dispatch_pointer(Pointer {
            kind: PointerKind::Wheel(wheel),
            col: 20,
            row: 10,
            mods: PLAIN,
            within: None,
        });
    }
    for action in [Action::ViewScrollUp, Action::ViewScrollDown] {
        app.dispatch(action);
    }
    for key in ["K", "J", "k", "j"] {
        press(&mut app, key);
    }
    type_command(&mut app, "newpat");
    assert_eq!(app.ui.roll.pitch_top, 100);
}

#[test]
fn a_clip_of_another_pattern_does_not_count() {
    let mut app = drum_app(vec![]);
    let clips = &mut app.project.tracks[0].clips;
    assert!(!clips.is_empty());
    for clip in clips {
        clip.pattern = PatternId(999);
    }
    assert_eq!(app.view().roll.drum.map(|d| d.no_clip), Some(true));
}

#[test]
fn the_lane_steps_between_two_hits_in_one_step() {
    let mut app = drum_app(vec![note(1, 0, 120, KICK), note(2, 120, 120, KICK)]);
    let velocities = |app: &App| -> Vec<u8> {
        let pattern = app.edited_pattern().unwrap();
        pattern.notes.iter().map(|n| n.velocity).collect()
    };
    press(&mut app, "t");
    assert_eq!(app.ui.roll.cursor_tick, 120, "the hit of the step");
    press(&mut app, "h");
    press(&mut app, "]");
    assert_eq!(velocities(&app), [98, 90]);
    press(&mut app, "l");
    press(&mut app, "x");
    assert_eq!(all(&app), [(0, 120, KICK)]);
    press(&mut app, "enter");
    assert_eq!(status(&app), "Note blocked");
    assert_eq!(all(&app), [(0, 120, KICK)]);
}

#[test]
fn a_press_near_the_edge_does_not_scroll() {
    let mut app = drum_app(vec![]);
    let roll = app.view().roll;
    let last = (Tick::from(roll.cols) - 2) * roll.ticks_per_col;
    let at = cell(&app, last, KICK);
    click(&mut app, Button::Left, at);
    assert_eq!(notes_of(&app).len(), 1);
    assert_eq!(app.ui.roll.scroll_tick, 0);
}

#[test]
fn the_middle_button_edits_nothing() {
    let mut app = drum_app(vec![note(1, 0, 240, KICK)]);
    for tick in [0, 480] {
        let at = cell(&app, tick, KICK);
        click(&mut app, Button::Middle, at);
    }
    assert_eq!(all(&app), [(0, 240, KICK)]);
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn a_press_after_the_last_step_of_its_column_takes_the_step_it_lies_in() {
    let mut app = drum_app(vec![]);
    // Triplet sixteenths over 640 ticks: the column at 600 runs into the end.
    press(&mut app, ".");
    press(&mut app, ",");
    press(&mut app, ",");
    app.project.patterns[0].length = 640;
    let at = cell(&app, 600, KICK);
    click(&mut app, Button::Left, at);
    assert_eq!(all(&app), [(480, 160, KICK)]);
}

/// The columns of the cursor and of the first hit.
fn cursor_and_hit(app: &App) -> (Option<u16>, u16) {
    let roll = app.view().roll;
    assert_eq!(roll.cursor.width_cols, 1);
    (roll.cursor.col, roll.notes[0].col)
}

#[test]
fn the_cursor_is_one_column_where_the_hit_is_drawn() {
    // Sixteenths, then triplet sixteenths, whose steps start inside columns.
    for (keys, step) in [(&[][..], 240), (&[".", ",", ","][..], 160)] {
        let mut app = drum_app(vec![]);
        for key in keys {
            press(&mut app, key);
        }
        assert_eq!(app.ui.roll.snap_ticks(), step);
        for n in 0..5 {
            put_cursor(&mut app, n * step, KICK);
            let before = app.view().roll.cursor.col;
            press(&mut app, "enter");
            let (cursor, hit) = cursor_and_hit(&app);
            assert_eq!((before, cursor), (Some(hit), Some(hit)), "step {n}");
            press(&mut app, "u");
        }
    }
}

#[test]
fn a_scrolled_grid_shows_the_cursor_only_where_its_hit_is() {
    // A hit late in the cursor's step of 480 ticks.
    let mut app = drum_app(vec![note(1, 720, 240, KICK)]);
    press(&mut app, ".");
    press(&mut app, ".");
    put_cursor(&mut app, 480, KICK);
    let (per_col, cols) = {
        let roll = app.view().roll;
        (roll.ticks_per_col, Tick::from(roll.cols))
    };
    // The step starts left of the window: the hit keeps the cursor.
    app.ui.roll.scroll_tick = 600;
    let (cursor, hit) = cursor_and_hit(&app);
    assert_eq!(cursor, Some(hit));
    // The hit is right of the window, its step's start still inside.
    app.ui.roll.scroll_tick = 720 - cols * per_col;
    let roll = app.view().roll;
    assert_eq!((roll.cursor.col, roll.notes.len()), (None, 0));
}

#[test]
fn the_cursor_stays_as_narrow_as_a_hit_at_every_zoom() {
    let mut app = drum_app(vec![note(1, 1440, 240, KICK)]);
    let mut zooms = Vec::new();
    for zoom in 0..ROLL_ZOOMS_TICKS_PER_COL.len() {
        app.ui.roll.zoom_index = zoom;
        // On the hit, and on the empty step before it.
        put_cursor(&mut app, 1440, KICK);
        let (cursor, hit) = cursor_and_hit(&app);
        assert_eq!(cursor, Some(hit), "zoom {zoom}");
        put_cursor(&mut app, 1200, KICK);
        let (cursor, _) = cursor_and_hit(&app);
        let ticks_per_col = app.ui.roll.ticks_per_col();
        assert_eq!(cursor.map(i64::from), Some(1200 / ticks_per_col));
        zooms.push(ticks_per_col);
    }
    assert!(zooms.contains(&30), "eight columns per 1/16: {zooms:?}");
}

#[test]
fn the_cursor_is_on_a_hit_that_starts_late_in_its_step() {
    let mut app = drum_app(vec![note(1, 720, 240, KICK)]);
    press(&mut app, ".");
    press(&mut app, ".");
    assert_eq!(app.ui.roll.snap_ticks(), 480);
    put_cursor(&mut app, 480, KICK);
    let (cursor, hit) = cursor_and_hit(&app);
    assert_eq!(cursor, Some(hit));
    put_cursor(&mut app, 480, KICK + 2);
    assert_ne!(app.view().roll.cursor.col, Some(hit), "another pad");
}

#[test]
fn a_hit_longer_than_the_window_is_not_marked_as_cut() {
    let app = drum_app(vec![note(1, 0, 15_360, KICK)]);
    let hit = app.view().roll.notes[0];
    assert_eq!((hit.width_cols, hit.cut_right), (1, false));
}
