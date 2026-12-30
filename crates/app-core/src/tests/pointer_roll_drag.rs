//! Pattern pointer drags (M12b S6): moving and resizing notes, the rectangle
//! select, and the undo, snapping and cancel rules they share. Each gesture is
//! compared with the keys that reach the same state.

use project::model::{Note, Project};
use project::timing::Tick;

use super::pointer_arr::{down, drag, gesture, up};
use super::pointer_roll::{cell, notes_of, roll_app};
use super::{note, press};
use crate::{App, Mode};

/// Ticks of one window column at the default zoom, and of one snap.
const COL: Tick = 120;
const SNAP: Tick = 240;

/// The cursor and mode: what the keys and the pointer must agree on.
type RollState = (Tick, u8, Option<(Tick, u8)>, Mode);

fn roll_state(app: &App) -> RollState {
    let roll = &app.ui.roll;
    (
        roll.cursor_tick,
        roll.cursor_pitch,
        roll.anchor,
        app.ui.mode,
    )
}

/// Everything a gesture and its keys must agree on, or a restore must bring
/// back: project, cursor and mode, history depth and the dirty flag.
fn outcome(app: &App) -> (Project, RollState, usize, bool) {
    (
        app.project.clone(),
        roll_state(app),
        app.history.undo_len(),
        app.dirty,
    )
}

/// The mouse and key apps reached the same project, cursor, mode and depth.
fn assert_same_outcome(mouse: &App, keys: &App) {
    let (project, state, depth, _) = outcome(mouse);
    let (key_project, key_state, key_depth, _) = outcome(keys);
    assert_eq!((project, state, depth), (key_project, key_state, key_depth));
}

fn on_note(app: &mut App, start: Tick, pitch: u8) {
    app.ui.roll.cursor_tick = start;
    app.ui.roll.cursor_pitch = pitch;
}

#[test]
fn roll_note_move_snaps_absolute_at_every_snap_incl_off_grid_note() {
    // Note 1 sits on the grid, note 2 does not.
    for (start, pitch) in [(480, 60), (130, 62)] {
        let mut app = roll_app(vec![note(1, start, SNAP * 2, pitch)]);
        let press_at = cell(&app, start + 20, pitch);
        down(&mut app, press_at);
        let mut seen = Vec::new();
        for step in 0..=10 {
            drag(&mut app, (press_at.0 + step, press_at.1));
            seen.push(notes_of(&app)[0].0);
        }
        up(&mut app, (press_at.0 + 10, press_at.1));
        // At the press column the note keeps its exact start; elsewhere it
        // snaps.
        assert_eq!(seen[0], start, "{start}");
        assert!(seen[1..].iter().all(|s| s % SNAP == 0), "{start}: {seen:?}");
        // Absolute: ten columns right is 1200 ticks from the press column.
        let raw = start + 10 * COL;
        let want = (raw + SNAP / 2) / SNAP * SNAP;
        assert_eq!(notes_of(&app)[0].0, want, "{start}");
        assert_eq!(app.history.undo_len(), 1);
    }
}

#[test]
fn roll_note_move_equals_shift_arrows() {
    let notes = vec![note(1, 480, 480, 60)];
    let mut mouse = roll_app(notes.clone());
    let from = cell(&mouse, 480, 60);
    gesture_to(&mut mouse, from, 4, -2);

    let mut keys = roll_app(notes);
    on_note(&mut keys, 480, 60);
    for k in ["shift-right", "shift-right", "shift-up", "shift-up"] {
        press(&mut keys, k);
    }
    assert_same_outcome(&mouse, &keys);
    assert_eq!(notes_of(&mouse), [(960, 480, 62)]);
    assert_eq!(mouse.history.undo_label(), Some("Move note"));
}

/// Two selected notes (one more outside the rectangle), the selection made
/// with the keys: `v`, four moves right and four up.
fn selection_app() -> App {
    let mut app = roll_app(vec![
        note(1, 0, 480, 60),
        note(2, 960, 240, 64),
        note(3, 1_440, 240, 64),
    ]);
    on_note(&mut app, 0, 60);
    press(&mut app, "v");
    for k in ["l", "l", "l", "l", "k", "k", "k", "k"] {
        press(&mut app, k);
    }
    app
}

#[test]
fn roll_selection_move_is_one_step_and_equals_keys() {
    let mut mouse = selection_app();
    let from = cell(&mouse, 0, 60);
    gesture_to(&mut mouse, from, 4, -1);

    // Up first: right, right, up would stack note 2 on note 3 (both pitch
    // 64) on the way, which the keys refuse; the drag only checks its target.
    let mut keys = selection_app();
    for k in ["shift-up", "shift-right", "shift-right"] {
        press(&mut keys, k);
    }
    assert_same_outcome(&mouse, &keys);
    assert_eq!(
        notes_of(&mouse),
        [(480, 480, 61), (1_440, 240, 64), (1_440, 240, 65)]
    );
    assert_eq!(mouse.ui.mode, Mode::Visual, "a selected note keeps Visual");
    assert_eq!(mouse.history.undo_len(), 1, "the whole selection, one step");
    press(&mut mouse, "u");
    assert_eq!(mouse.history.undo_len(), 0);
}

/// A drag that would stack a note on another of its pitch stops at the last
/// valid position, as the keys refuse the same move (audit B20).
#[test]
fn roll_note_drag_never_stacks_same_pitch_notes() {
    let mut app = roll_app(vec![note(1, 960, 240, 64), note(2, 1_440, 240, 64)]);
    let from = cell(&app, 960, 64);
    let (x, y) = from;
    gesture(&mut app, from, &[(x + 2, y), (x + 4, y)]);
    assert_eq!(notes_of(&app), [(1_200, 240, 64), (1_440, 240, 64)]);
    assert_eq!(app.history.undo_len(), 1);
}

/// A drag from `from` to `cols` columns and `rows` rows away.
fn gesture_to(app: &mut App, from: (u16, u16), cols: i32, rows: i32) {
    let (x, y) = from;
    let to = (
        u16::try_from(i32::from(x) + cols).unwrap(),
        u16::try_from(i32::from(y) + rows).unwrap(),
    );
    gesture(app, from, &[to]);
}

#[test]
fn roll_selected_note_drag_stays_in_visual() {
    let mut app = selection_app();
    let cursor = roll_state(&app);
    let from = cell(&app, 0, 60);
    down(&mut app, from);
    assert_eq!(roll_state(&app), cursor, "the press leaves the cursor");
    assert!(app.ui.roll.selected.is_some(), "the selection is frozen");
    drag(&mut app, (from.0 + 2, from.1));
    up(&mut app, (from.0 + 2, from.1));
    assert_eq!(app.ui.mode, Mode::Visual);
    assert!(app.ui.roll.anchor.is_some());
    // A note outside the selection is a plain click: it leaves Visual.
    let outside = cell(&app, 1_440, 64);
    down(&mut app, outside);
    up(&mut app, outside);
    assert_eq!(app.ui.mode, Mode::Normal);
}

/// Two notes of pitch 64 and one more after them; the second pitch-64 note
/// limits the first one's room.
fn resize_notes() -> Vec<Note> {
    vec![note(1, 480, 480, 64), note(2, 1_200, 240, 64)]
}

#[test]
fn roll_note_resize_equals_longer_keys_and_respects_room_after() {
    // (columns dragged, `>` presses, expected length)
    for (cols, longer, length) in [(2, 1, 720), (6, 3, 720), (-2, 0, 240)] {
        let mut mouse = roll_app(resize_notes());
        let end = cell(&mouse, 840, 64);
        gesture_to(&mut mouse, end, cols, 0);

        let mut keys = roll_app(resize_notes());
        on_note(&mut keys, 480, 64);
        for _ in 0..longer {
            press(&mut keys, ">");
        }
        if cols < 0 {
            press(&mut keys, "<");
        }
        assert_eq!(notes_of(&mouse)[0], (480, length, 64), "{cols} columns");
        assert_same_outcome(&mouse, &keys);
        assert_eq!(mouse.history.undo_label(), Some("Resize note"));
        assert_eq!(notes_of(&mouse)[1], (1_200, 240, 64), "the neighbour stays");
    }
}

#[test]
fn roll_selection_resize_applies_delta_per_note() {
    let notes = vec![
        note(1, 0, 480, 60),
        note(2, 960, 240, 64),
        note(3, 1_440, 240, 64),
    ];
    let make = || {
        let mut app = roll_app(notes.clone());
        on_note(&mut app, 0, 60);
        press(&mut app, "v");
        for k in ["l", "l", "l", "l", "k", "k", "k", "k"] {
            press(&mut app, k);
        }
        app
    };
    // (columns dragged, lengths of notes 1 and 2)
    for (cols, a, b) in [(2, 720, 480), (4, 960, 480), (-2, 240, 240)] {
        let mut mouse = make();
        let end = cell(&mouse, 360, 60);
        gesture_to(&mut mouse, end, cols, 0);
        let lengths: Vec<Tick> = notes_of(&mouse).iter().map(|n| n.1).collect();
        assert_eq!(lengths, [a, b, 240], "{cols} columns");
        assert_eq!(mouse.history.undo_len(), 1);

        // The keys act per note too: `>` or `<` on the selection.
        let mut keys = make();
        let key = if cols < 0 { "<" } else { ">" };
        for _ in 0..cols.unsigned_abs() / 2 {
            press(&mut keys, key);
        }
        assert_eq!(mouse.project, keys.project, "{cols} columns");
    }
}

/// A shortening drag on a mixed selection never lengthens a note shorter
/// than a snap (snap 240: the 480 note shrinks, the 120 note stays), as `<`.
#[test]
fn roll_selection_shorten_never_lengthens_a_short_note() {
    let notes = vec![note(1, 0, 480, 60), note(2, 960, 120, 64)];
    let make = || {
        let mut app = roll_app(notes.clone());
        on_note(&mut app, 0, 60);
        press(&mut app, "v");
        for k in ["l", "l", "l", "l", "k", "k", "k", "k"] {
            press(&mut app, k);
        }
        app
    };
    let mut mouse = make();
    let end = cell(&mouse, 360, 60);
    gesture_to(&mut mouse, end, -2, 0);
    let lengths: Vec<Tick> = notes_of(&mouse).iter().map(|n| n.1).collect();
    assert_eq!(lengths, [240, 120], "the short note keeps its length");

    let mut keys = make();
    press(&mut keys, "<");
    assert_eq!(mouse.project, keys.project);
}

#[test]
fn roll_width_one_note_has_no_resize_zone() {
    let mut app = roll_app(vec![note(1, 480, COL, 60)]);
    let at = cell(&app, 480, 60);
    gesture_to(&mut app, at, 4, 0);
    assert_eq!(notes_of(&app), [(960, COL, 60)], "moved, not resized");
    assert_eq!(app.history.undo_label(), Some("Move note"));
}

#[test]
fn roll_drag_with_600ms_pause_is_one_step() {
    let mut app = roll_app(vec![note(1, 480, 480, 60)]);
    let from = cell(&app, 480, 60);
    down(&mut app, from);
    drag(&mut app, (from.0 + 2, from.1));
    let now = app.now_ms;
    app.set_now_ms(now + 600);
    drag(&mut app, (from.0 + 4, from.1));
    up(&mut app, (from.0 + 4, from.1));
    assert_eq!(notes_of(&app), [(960, 480, 60)]);
    assert_eq!(app.history.undo_len(), 1);
    press(&mut app, "u");
    assert_eq!(notes_of(&app), [(480, 480, 60)]);
}

#[test]
fn roll_drag_does_not_merge_with_preceding_key_nudge() {
    let mut app = roll_app(vec![note(1, 480, 480, 60)]);
    on_note(&mut app, 480, 60);
    press(&mut app, "shift-right");
    assert_eq!(app.history.undo_len(), 1);
    // Within 500 ms of the nudge: the drag is a step of its own.
    let from = cell(&app, 720, 60);
    gesture_to(&mut app, from, 2, 0);
    assert_eq!(notes_of(&app), [(960, 480, 60)]);
    assert_eq!(app.history.undo_len(), 2);
}

#[test]
fn roll_click_on_note_without_move_does_not_split_nudge() {
    let mut app = roll_app(vec![note(1, 480, 480, 60)]);
    on_note(&mut app, 480, 60);
    press(&mut app, "shift-right");
    let at = cell(&app, 720, 60);
    down(&mut app, at);
    up(&mut app, at);
    press(&mut app, "shift-right");
    assert_eq!(notes_of(&app), [(960, 480, 60)]);
    assert_eq!(app.history.undo_len(), 1, "nudge, click, nudge: one step");
}

#[test]
fn roll_drag_blocked_outside_pattern_keeps_last_valid() {
    let mut app = roll_app(vec![note(1, 2_880, 480, 60)]);
    app.project.patterns[0].length = 3_840;
    let from = cell(&app, 2_880, 60);
    down(&mut app, from);
    drag(&mut app, (from.0 + 4, from.1));
    assert_eq!(notes_of(&app)[0].0, 3_360);
    // The start would be at the pattern's end: refused, the note stays.
    drag(&mut app, (from.0 + 9, from.1));
    assert_eq!(notes_of(&app)[0].0, 3_360, "keeps the last valid position");
    // A pitch past 127 is refused the same way.
    drag(&mut app, (from.0 + 4, 0));
    let pitch = notes_of(&app)[0].2;
    assert!(pitch > 60 && pitch <= 127);
    up(&mut app, (from.0 + 4, 0));
    assert_eq!(app.history.undo_len(), 1);
}

#[test]
fn roll_drag_to_start_leaves_no_step_keeps_visual_and_redo() {
    let mut app = roll_app(vec![note(1, 0, 480, 60), note(2, 960, 240, 60)]);
    // A redo entry to keep: add a note and undo it.
    on_note(&mut app, 3_000, 70);
    press(&mut app, "enter");
    press(&mut app, "u");
    assert_eq!(app.history.redo_label(), Some("Add note"));
    on_note(&mut app, 0, 60);
    press(&mut app, "v");
    for k in ["l", "l", "l", "l"] {
        press(&mut app, k);
    }
    let (before, state, depth, dirty) = outcome(&app);
    assert_eq!(depth, 0);
    let from = cell(&app, 0, 60);
    down(&mut app, from);
    drag(&mut app, (from.0 + 6, from.1));
    assert_ne!(app.project, before);
    drag(&mut app, from);
    up(&mut app, from);
    // Project, cursor, mode, no step and the dirty flag, all as before.
    assert_eq!(outcome(&app), (before, state, 0, dirty));
    assert_eq!(app.history.redo_label(), Some("Add note"), "redo kept");
}

/// Drags `from` to `cols` columns away and back, releasing at `from`, with
/// a redo entry kept; the gesture must change nothing at all.
fn assert_away_and_back_is_a_no_op(notes: Vec<Note>, press_at: (Tick, u8), cols: u16) {
    let cursor = (notes[0].start, notes[0].pitch);
    let mut app = roll_app(notes);
    on_note(&mut app, 3_000, 70);
    press(&mut app, "enter");
    press(&mut app, "u");
    // A press puts the cursor on the note's start.
    on_note(&mut app, cursor.0, cursor.1);
    let before = outcome(&app);
    let from = cell(&app, press_at.0, press_at.1);
    down(&mut app, from);
    drag(&mut app, (from.0 + cols, from.1));
    assert_ne!(app.project, before.0, "the drag changed something");
    drag(&mut app, from);
    up(&mut app, from);
    assert_eq!(outcome(&app), before);
    assert_eq!(app.history.redo_label(), Some("Add note"), "redo kept");
}

#[test]
fn roll_off_grid_move_away_and_back_is_a_no_op() {
    // Snap 240: a note at 100 is off the grid; a selection too.
    assert_away_and_back_is_a_no_op(vec![note(1, 100, 480, 60)], (100, 60), 2);
    let mut app = roll_app(vec![note(1, 100, 480, 60), note(2, 700, 240, 62)]);
    on_note(&mut app, 100, 60);
    press(&mut app, "v");
    for k in ["l", "l", "l", "l", "l", "l", "k", "k"] {
        press(&mut app, k);
    }
    let before = outcome(&app);
    let from = cell(&app, 100, 60);
    down(&mut app, from);
    drag(&mut app, (from.0 + 3, from.1));
    assert_ne!(app.project, before.0);
    drag(&mut app, from);
    up(&mut app, from);
    assert_eq!(outcome(&app), before);
}

#[test]
fn roll_off_grid_resize_away_and_back_is_a_no_op() {
    // Ends at 500, off the snap-240 grid; the end cell is the one at 499.
    assert_away_and_back_is_a_no_op(vec![note(1, 0, 500, 60)], (499, 60), 3);
}

#[test]
fn roll_drag_cancel_with_esc_restores_everything() {
    let mut app = roll_app(vec![note(1, 480, 480, 60)]);
    let from = cell(&app, 480, 60);
    down(&mut app, from);
    let before = outcome(&app);
    drag(&mut app, (from.0 + 4, from.1 - 1));
    assert_ne!(app.project, before.0);
    press(&mut app, "esc");
    assert!(app.ui.drag.is_none());
    assert_eq!(outcome(&app), before);
}

/// The keys of a rectangle: `v`, then moves.
#[test]
fn roll_rect_select_equals_v_plus_moves() {
    let mut mouse = roll_app(vec![note(1, 960, 240, 62), note(2, 3_000, 240, 64)]);
    let from = cell(&mouse, 480, 60);
    gesture_to(&mut mouse, from, 6, -3);

    let mut keys = roll_app(vec![note(1, 960, 240, 62), note(2, 3_000, 240, 64)]);
    on_note(&mut keys, 480, 60);
    for k in ["v", "l", "l", "l", "k", "k", "k"] {
        press(&mut keys, k);
    }
    assert_same_outcome(&mouse, &keys);
    assert_eq!(mouse.ui.roll.anchor, Some((480, 60)));
    assert_eq!(mouse.selected_notes().len(), 1);
    assert_eq!(mouse.selected_notes(), keys.selected_notes());
    assert_eq!(mouse.history.undo_len(), 0);
}

#[test]
fn roll_rect_drag_has_no_history_and_esc_cancels() {
    let mut app = roll_app(vec![note(1, 960, 240, 62)]);
    // A press on a cell alone is a click: no Visual mode.
    let from = cell(&app, 480, 60);
    down(&mut app, from);
    drag(&mut app, from);
    assert_eq!(app.ui.mode, Mode::Normal);
    drag(&mut app, (from.0 + 4, from.1));
    assert_eq!(app.ui.mode, Mode::Visual);
    assert_eq!(app.history.undo_len(), 0);
    assert!(!app.history.gesture_open(), "a selection opens no gesture");
    press(&mut app, "esc");
    assert_eq!(app.ui.mode, Mode::Normal, "Esc cancels the drag");
    assert!(app.ui.roll.anchor.is_none());
    assert_eq!(
        (app.ui.roll.cursor_tick, app.ui.roll.cursor_pitch),
        (480, 60)
    );
    // Released: the selection stays.
    app.set_now_ms(10_000);
    gesture_to(&mut app, from, 6, -2);
    assert_eq!(app.ui.mode, Mode::Visual);
    assert_eq!(app.selected_notes().len(), 1);
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn roll_100_note_drag_chain_count() {
    let notes: Vec<Note> = (0..100)
        .map(|i| note(i + 1, 120 * i64::try_from(i).unwrap(), COL, 60))
        .collect();
    let mut app = roll_app(notes);
    let before = app.project.clone();
    app.ui.mode = Mode::Visual;
    app.ui.roll.anchor = Some((0, 60));
    on_note(&mut app, 99 * COL, 60);
    let from = cell(&app, 0, 60);
    down(&mut app, from);
    for i in 0..50 {
        let dx = if i % 2 == 0 { 2 } else { 4 };
        drag(&mut app, (from.0 + dx, from.1));
    }
    up(&mut app, (from.0 + 4, from.1));
    assert_eq!(app.history.undo_len(), 1, "fifty updates, one step");
    assert_eq!(notes_of(&app)[0].0, 480);
    press(&mut app, "u");
    assert_eq!(app.project, before);
}

/// An empty cell of the rectangle grabs the whole selection, like a selected
/// note does.
#[test]
fn roll_empty_cell_in_the_selection_moves_it_like_a_note() {
    let mut by_note = selection_app();
    let from = cell(&by_note, 0, 60);
    gesture_to(&mut by_note, from, 4, -1);

    let mut by_cell = selection_app();
    let from = cell(&by_cell, 720, 62);
    gesture_to(&mut by_cell, from, 4, -1);
    assert_same_outcome(&by_cell, &by_note);
    assert_eq!(by_cell.ui.mode, Mode::Visual);

    // The rectangle moved along: its cells grab it again.
    let from = cell(&by_cell, 1_200, 63);
    gesture_to(&mut by_cell, from, -4, 1);
    assert_eq!(notes_of(&by_cell), notes_of(&selection_app()));
    assert_eq!(by_cell.history.undo_len(), 2);
}

#[test]
fn roll_click_in_the_selection_is_a_plain_click() {
    let mut app = selection_app();
    let at = cell(&app, 720, 62);
    down(&mut app, at);
    assert_eq!(app.ui.mode, Mode::Visual, "not decided at the press");
    up(&mut app, at);
    assert_eq!(roll_state(&app), (720, 62, None, Mode::Normal));
    assert_eq!(app.history.undo_len(), 0);
    // The second click of a double click adds a note, as anywhere else.
    down(&mut app, at);
    up(&mut app, at);
    let notes = notes_of(&app);
    assert_eq!(notes.len(), 4);
    assert!(notes.contains(&(720, SNAP, 62)), "{notes:?}");
}

#[test]
fn roll_esc_restores_a_selection_dragged_by_an_empty_cell() {
    let mut app = selection_app();
    // An undone move: something to redo that the cancel must keep.
    press(&mut app, "shift-up");
    let moved = notes_of(&app);
    press(&mut app, "u");
    on_note(&mut app, 0, 60);
    press(&mut app, "v");
    on_note(&mut app, 960, 64);
    let before = outcome(&app);
    let selected = app.selected_notes();
    assert_eq!(selected.len(), 2);
    let from = cell(&app, 720, 62);
    down(&mut app, from);
    drag(&mut app, (from.0 + 4, from.1));
    press(&mut app, "esc");
    assert_eq!(outcome(&app), before);
    assert_eq!(app.selected_notes(), selected);
    press(&mut app, "ctrl-r");
    assert_eq!(notes_of(&app), moved, "the redo step is still there");
}

#[test]
fn roll_empty_cell_starts_a_rectangle_outside_or_without_notes() {
    let mut app = selection_app();
    let from = cell(&app, 1_680, 66);
    gesture_to(&mut app, from, 2, -1);
    assert_eq!(app.ui.roll.anchor, Some((1_680, 66)), "outside: a new one");
    assert!(app.selected_notes().is_empty());
    let from = cell(&app, 1_680, 67);
    gesture_to(&mut app, from, 2, -1);
    assert_eq!(app.ui.roll.anchor, Some((1_680, 67)), "nothing to move");
    assert_eq!(app.history.undo_len(), 0);
}

/// Out and back between two frames: only the last position is applied, but
/// it was a drag, so the selection stays.
#[test]
fn roll_quick_drag_out_and_back_keeps_the_selection() {
    let mut app = selection_app();
    let from = cell(&app, 720, 62);
    down(&mut app, from);
    for col in [from.0 + 3, from.0] {
        app.dispatch_pointer(crate::Pointer {
            kind: crate::PointerKind::Drag(crate::Button::Left),
            col,
            row: from.1,
            mods: crate::Modifiers::default(),
            within: None,
        });
    }
    up(&mut app, from);
    assert_eq!(app.ui.mode, Mode::Visual);
    assert_eq!(app.selected_notes().len(), 2);
    assert_eq!(app.history.undo_len(), 0);
}

/// Zoomed out, a selection can start inside a column: every cell drawn as
/// selected grabs it, also the one whose own tick is before the rectangle.
#[test]
fn roll_partly_selected_column_grabs_the_selection() {
    let mut app = roll_app(vec![note(1, 240, 240, 60), note(2, 480, 240, 64)]);
    while app.ui.roll.ticks_per_col() < 960 {
        press(&mut app, "Z");
    }
    on_note(&mut app, 240, 60);
    press(&mut app, "v");
    on_note(&mut app, 480, 64);
    let from = cell(&app, 0, 62);
    assert!(app.view().roll.selection.is_some());
    gesture_to(&mut app, from, 1, 0);
    let starts: Vec<Tick> = notes_of(&app).iter().map(|n| n.0).collect();
    assert_eq!(starts, [1_200, 1_440]);
    assert_eq!(app.ui.mode, Mode::Visual);
}
