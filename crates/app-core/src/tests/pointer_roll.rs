//! Pattern pointer gestures (M12b S5): placing the cursor, the double click
//! that adds a note, the right click that deletes one, the hit-test's overlap
//! rule and the wheel. Each click gesture is compared with the keys.

use project::ids::NoteId;
use project::model::{Note, Project};
use project::timing::Tick;

use super::hit::{SIZES, body_of};
use super::pointer_arr::mouse;
use super::{note, press, status};
use crate::{
    App, Button, KEY_WIDTH, LANE_ROWS, Mode, Modifiers, NotePart, Pointer, PointerKind, RollGeom,
    Target, Viewport, Wheel, default_song, hit_roll,
};

pub(super) const PLAIN: Modifiers = Modifiers {
    ctrl: false,
    alt: false,
    shift: false,
};

/// A Pattern screen on a `w` x `h` terminal over a song whose pattern holds
/// `notes`.
pub(super) fn roll_app_sized(notes: Vec<Note>, (w, h): (u16, u16)) -> App {
    let mut p: Project = default_song();
    p.patterns[0].notes = notes;
    p.next_session_id = 1000;
    let mut app = App::recording(p);
    set_roll_body(&mut app, body_of(w, h));
    app.history.clear();
    app
}

/// Reports a Pattern screen body to `app`, as the renderer does.
pub(super) fn set_roll_body(app: &mut App, body: crate::CellRect) {
    let (roll_cols, roll_rows) = RollGeom::new(body, LANE_ROWS).viewport_counts();
    app.set_viewport(Viewport {
        roll_cols,
        roll_rows,
        lane_rows: LANE_ROWS,
        body,
        ..Viewport::default()
    });
}

pub(super) fn roll_app(notes: Vec<Note>) -> App {
    roll_app_sized(notes, SIZES[0])
}

/// The absolute cell of `(tick, pitch)` in the window (the column that holds
/// the tick).
pub(super) fn cell(app: &App, tick: Tick, pitch: u8) -> (u16, u16) {
    let vp = &app.ui.viewport;
    let grid = RollGeom::new(vp.body, vp.lane_rows).grid();
    let roll = &app.ui.roll;
    let col = (tick - roll.scroll_tick) / roll.ticks_per_col();
    let row = i32::from(roll.pitch_top) - i32::from(pitch);
    (
        grid.x + u16::try_from(col).unwrap(),
        grid.y + u16::try_from(row).unwrap(),
    )
}

pub(super) fn click(app: &mut App, button: Button, at: (u16, u16)) {
    mouse(app, PointerKind::Down(button), at);
    mouse(app, PointerKind::Up(button), at);
}

fn left(app: &mut App, at: (u16, u16)) {
    click(app, Button::Left, at);
}

fn left_at(app: &mut App, tick: Tick, pitch: u8) {
    let at = cell(app, tick, pitch);
    left(app, at);
}

fn right_at(app: &mut App, tick: Tick, pitch: u8) {
    let at = cell(app, tick, pitch);
    click(app, Button::Right, at);
}

fn wheel(app: &mut App, wheel: Wheel, mods: Modifiers, col: u16) {
    app.dispatch_pointer(Pointer {
        kind: PointerKind::Wheel(wheel),
        col,
        row: 10,
        mods,
        within: None,
    });
}

fn target(app: &App, at: (u16, u16)) -> Option<Target> {
    let vp = &app.ui.viewport;
    hit_roll(&RollGeom::new(vp.body, vp.lane_rows), &app.view().roll, at)
}

pub(super) fn notes_of(app: &App) -> Vec<(Tick, Tick, u8)> {
    let pattern = app.edited_pattern().unwrap();
    pattern
        .notes
        .iter()
        .map(|n| (n.start, n.length, n.pitch))
        .collect()
}

#[test]
fn roll_click_places_cursor_snap_floor() {
    let mut app = roll_app(vec![]);
    let before = app.project.clone();
    // The tick 500 is in the column starting at 480; snap 240 floors to 480.
    let at = cell(&app, 500, 62);
    left(&mut app, at);
    assert_eq!(
        (app.ui.roll.cursor_tick, app.ui.roll.cursor_pitch),
        (480, 62)
    );
    // Tick 600 is column 5 (600 / 120); the snap floor is 480, not 600.
    left_at(&mut app, 600, 55);
    assert_eq!(
        (app.ui.roll.cursor_tick, app.ui.roll.cursor_pitch),
        (480, 55)
    );
    assert_eq!(app.project, before, "a click edits nothing");
    assert_eq!(app.history.undo_len(), 0);
    // The cursor is where `l` and `k` keys would reach.
    let mut keys = roll_app(vec![]);
    keys.ui.roll.cursor_tick = 0;
    keys.ui.roll.cursor_pitch = 60;
    press(&mut keys, "l");
    press(&mut keys, "l");
    let mut clicked = roll_app(vec![]);
    clicked.ui.roll.cursor_pitch = 60;
    left_at(&mut clicked, 2 * 240 + 100, 60);
    assert_eq!(clicked.ui.roll.cursor_tick, keys.ui.roll.cursor_tick);
    assert_eq!(clicked.ui.roll.cursor_pitch, keys.ui.roll.cursor_pitch);
}

#[test]
fn roll_click_on_note_puts_cursor_on_its_start() {
    let mut app = roll_app(vec![note(1, 480, 960, 64)]);
    left_at(&mut app, 1_200, 64);
    assert_eq!(
        (app.ui.roll.cursor_tick, app.ui.roll.cursor_pitch),
        (480, 64)
    );
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn roll_click_outside_the_grid_does_nothing() {
    let mut app = roll_app(vec![]);
    let cursor = (app.ui.roll.cursor_tick, app.ui.roll.cursor_pitch);
    let grid = RollGeom::new(app.ui.viewport.body, LANE_ROWS);
    let gutter = (grid.inner().x + KEY_WIDTH - 1, grid.grid().y);
    let ruler = (grid.grid().x + 3, grid.ruler_row().y);
    let lane = (grid.grid().x + 3, grid.lane_area().y + 1);
    for at in [gutter, ruler, lane, (0, 0)] {
        left(&mut app, at);
        assert_eq!((app.ui.roll.cursor_tick, app.ui.roll.cursor_pitch), cursor);
        assert_eq!(target(&app, at), None, "{at:?}");
    }
}

#[test]
fn roll_click_leaves_visual_and_lane_focus() {
    let mut app = roll_app(vec![note(1, 0, 240, 60), note(2, 480, 240, 62)]);
    app.ui.roll.cursor_pitch = 60;
    press(&mut app, "v");
    press(&mut app, "l");
    assert_eq!(app.ui.mode, Mode::Visual);
    left_at(&mut app, 960, 70);
    assert_eq!(app.ui.mode, Mode::Normal);
    assert!(app.ui.roll.anchor.is_none() && app.ui.roll.selected.is_none());
    assert_eq!(app.ui.roll.cursor_tick, 960);

    // Lane focus: a click on a note leaves it and does not edit.
    press(&mut app, "t");
    assert!(app.ui.roll.lane_focus);
    left_at(&mut app, 480, 62);
    assert!(!app.ui.roll.lane_focus);
    assert_eq!(
        (app.ui.roll.cursor_tick, app.ui.roll.cursor_pitch),
        (480, 62)
    );
    assert_eq!(app.history.undo_len(), 0);
}

fn double_click(app: &mut App, at: (u16, u16), gap_ms: u64) {
    mouse(app, PointerKind::Down(Button::Left), at);
    mouse(app, PointerKind::Up(Button::Left), at);
    let now = app.now_ms;
    app.set_now_ms(now + gap_ms);
    mouse(app, PointerKind::Down(Button::Left), at);
    mouse(app, PointerKind::Up(Button::Left), at);
}

#[test]
fn roll_double_click_adds_one_snap_note_like_enter() {
    let mut app = roll_app(vec![]);
    app.set_now_ms(1_000);
    let at = cell(&app, 960, 64);
    double_click(&mut app, at, 200);
    assert_eq!(notes_of(&app), [(960, 240, 64)], "one snap long");
    assert_eq!(app.history.undo_len(), 1);
    assert_eq!(app.history.undo_label(), Some("Add note"));

    let mut keys = roll_app(vec![]);
    keys.ui.roll.cursor_tick = 960;
    keys.ui.roll.cursor_pitch = 64;
    press(&mut keys, "enter");
    assert_eq!(app.project, keys.project, "the same note, the same id");
    assert_eq!(app.history.undo_len(), keys.history.undo_len());

    // `u` takes the note away again: one step.
    press(&mut app, "u");
    assert!(notes_of(&app).is_empty());
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn roll_double_click_at_the_window_edge_does_not_scroll() {
    let mut app = roll_app(vec![]);
    app.set_now_ms(1_000);
    let roll = &app.ui.roll;
    let last_col =
        roll.scroll_tick + Tick::from(app.ui.viewport.roll_cols - 1) * roll.ticks_per_col();
    let top = app.ui.roll.pitch_top;
    for (tick, pitch) in [(last_col, 60), (480, top), (last_col, top)] {
        let at = cell(&app, tick, pitch);
        let view = (app.ui.roll.scroll_tick, app.ui.roll.pitch_top);
        double_click(&mut app, at, 100);
        assert!(
            notes_of(&app).iter().any(|n| n.2 == pitch),
            "added at {tick}, {pitch}"
        );
        assert_eq!((app.ui.roll.scroll_tick, app.ui.roll.pitch_top), view);
        assert!(!app.ui.view_pinned, "the pin is scoped to the press");
        app.set_now_ms(app.now_ms + 1_000);
    }
}

#[test]
fn roll_press_on_a_cut_left_note_keeps_the_view_and_a_usable_cursor() {
    let mut app = roll_app(vec![note(1, 0, 960, 60)]);
    app.ui.roll.scroll_tick = 480;
    let view = (app.ui.roll.scroll_tick, app.ui.roll.pitch_top);
    left_at(&mut app, 600, 60);
    assert_eq!((app.ui.roll.scroll_tick, app.ui.roll.pitch_top), view);
    // The cursor is on the first shown column, still on the note.
    assert_eq!(app.ui.roll.cursor_tick, 480);
    assert_eq!(app.note_under_cursor().map(|n| n.id), Some(NoteId(1)));

    right_at(&mut app, 600, 60);
    assert!(notes_of(&app).is_empty(), "deleted");
    assert_eq!((app.ui.roll.scroll_tick, app.ui.roll.pitch_top), view);
}

#[test]
fn roll_double_click_window_is_350_ms() {
    for (gap, added) in [(350, 1), (351, 0)] {
        let mut app = roll_app(vec![]);
        app.set_now_ms(5_000);
        let at = cell(&app, 480, 60);
        double_click(&mut app, at, gap);
        assert_eq!(notes_of(&app).len(), added, "gap {gap} ms");
    }
    // Two clicks on different cells are not a double click.
    let mut app = roll_app(vec![]);
    left_at(&mut app, 480, 60);
    left_at(&mut app, 480, 61);
    assert!(notes_of(&app).is_empty());
    // A third click after a double click starts over.
    let mut app = roll_app(vec![]);
    app.set_now_ms(100);
    let at = cell(&app, 480, 60);
    double_click(&mut app, at, 10);
    assert_eq!(notes_of(&app).len(), 1);
    left(&mut app, at);
    assert_eq!(notes_of(&app).len(), 1, "the third click is a single click");
}

#[test]
fn roll_double_click_on_a_note_does_not_delete_it() {
    let mut app = roll_app(vec![note(1, 480, 480, 60)]);
    let at = cell(&app, 480, 60);
    double_click(&mut app, at, 100);
    assert_eq!(notes_of(&app), [(480, 480, 60)]);
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn roll_right_click_note_deletes_like_x() {
    let notes = vec![note(1, 0, 240, 60), note(2, 480, 480, 64)];
    let mut app = roll_app(notes.clone());
    right_at(&mut app, 720, 64);
    assert_eq!(notes_of(&app), [(0, 240, 60)]);
    assert_eq!(app.history.undo_len(), 1);
    assert_eq!(app.history.undo_label(), Some("Delete note"));

    let mut keys = roll_app(notes);
    keys.ui.roll.cursor_tick = 480;
    keys.ui.roll.cursor_pitch = 64;
    press(&mut keys, "x");
    assert_eq!(app.project, keys.project);
    assert_eq!(app.history.undo_len(), keys.history.undo_len());

    // Right click on an empty cell does nothing.
    let mut app = roll_app(vec![note(1, 0, 240, 60)]);
    right_at(&mut app, 1_200, 70);
    assert_eq!(app.history.undo_len(), 0);
    assert_eq!(notes_of(&app).len(), 1);
}

#[test]
fn roll_hit_resolves_overlap_like_note_under() {
    // Two notes of one pitch overlap on [240, 480): the later start wins
    // there, the earlier one outside.
    let mut app = roll_app(vec![note(1, 0, 480, 60), note(2, 240, 480, 60)]);
    let pitch = 60;
    let id_at = |app: &App, tick| match target(app, cell(app, tick, pitch)) {
        Some(Target::RollNote { id, .. }) => id,
        other => panic!("tick {tick}: {other:?}"),
    };
    assert_eq!(id_at(&app, 0), NoteId(1));
    assert_eq!(id_at(&app, 240), NoteId(2), "starts last");
    assert_eq!(id_at(&app, 360), NoteId(2));
    assert_eq!(id_at(&app, 600), NoteId(2));
    let pattern = app.edited_pattern().unwrap();
    for tick in [0, 240, 360, 600] {
        let under = roll_under(pattern, tick, pitch);
        assert_eq!(under, id_at(&app, tick), "tick {tick}");
    }
    // The click puts the cursor on the winning note's start.
    left_at(&mut app, 360, pitch);
    assert_eq!(app.ui.roll.cursor_tick, 240);
}

fn roll_under(pattern: &project::model::Pattern, tick: Tick, pitch: u8) -> NoteId {
    crate::roll_math::note_under(pattern, tick, pitch)
        .unwrap()
        .id
}

#[test]
fn roll_hit_ignores_notes_past_the_pattern_end_and_the_blank_after_it() {
    let mut app = roll_app(vec![note(1, 4 * 3840 - 240, 240, 60)]);
    app.project.patterns[0].length = 3840;
    assert!(matches!(
        target(&app, cell(&app, 0, 60)),
        Some(Target::RollCell { .. })
    ));
    app.ui.roll.scroll_tick = 3840 - 240 * 4;
    let end = cell(&app, 3840 - 120, 60);
    assert!(matches!(target(&app, end), Some(Target::RollCell { .. })));
    let past = (end.0 + 1, end.1);
    assert_eq!(target(&app, past), None, "the blank past the pattern's end");
}

#[test]
fn roll_note_end_cell_is_the_resize_zone_only_from_two_columns() {
    let mut app = roll_app(vec![note(1, 480, 480, 60), note(2, 1_920, 120, 62)]);
    let part = |app: &App, tick, pitch| match target(app, cell(app, tick, pitch)) {
        Some(Target::RollNote { part, .. }) => part,
        other => panic!("{other:?}"),
    };
    assert_eq!(part(&app, 480, 60), NotePart::Body);
    assert_eq!(
        part(&app, 840, 60),
        NotePart::End,
        "the last of four columns"
    );
    assert_eq!(part(&app, 1_920, 62), NotePart::Body, "one column wide");
    // A note cut by the window's right edge has no end cell.
    app.ui.roll.scroll_tick = 0;
    let cols = app.ui.viewport.roll_cols;
    app.project.patterns[0].length = 4 * 3840;
    let long = note(3, 120 * (i64::from(cols) - 2), 960, 64);
    app.project.patterns[0].notes.push(long);
    let last = cell(&app, 120 * (i64::from(cols) - 1), 64);
    assert!(matches!(
        target(&app, last),
        Some(Target::RollNote {
            part: NotePart::Body,
            ..
        })
    ));
}

#[test]
fn roll_wheel_scroll_and_zoom() {
    let mut app = roll_app(vec![note(1, 0, 240, 60)]);
    let before = app.project.clone();
    let cursor = (app.ui.roll.cursor_tick, app.ui.roll.cursor_pitch);
    let top = app.ui.roll.pitch_top;
    wheel(&mut app, Wheel::Up, PLAIN, 20);
    assert_eq!(
        app.ui.roll.pitch_top,
        (top + 3).min(127),
        "up: higher pitches"
    );
    for _ in 0..100 {
        wheel(&mut app, Wheel::Up, PLAIN, 20);
    }
    assert_eq!(app.ui.roll.pitch_top, 127, "clamped at the top");
    for _ in 0..200 {
        wheel(&mut app, Wheel::Down, PLAIN, 20);
    }
    let rows = app.ui.viewport.roll_rows;
    assert_eq!(app.ui.roll.pitch_top, rows - 1, "the lowest row is pitch 0");
    assert_eq!(
        (app.ui.roll.cursor_tick, app.ui.roll.cursor_pitch),
        cursor,
        "the wheel never moves the cursor"
    );

    // Alt-wheel and the sideways wheel: four columns a notch, clamped.
    let alt = Modifiers { alt: true, ..PLAIN };
    wheel(&mut app, Wheel::Down, alt, 20);
    assert_eq!(app.ui.roll.scroll_tick, 4 * 120);
    wheel(&mut app, Wheel::Right, PLAIN, 20);
    assert_eq!(app.ui.roll.scroll_tick, 8 * 120);
    for _ in 0..1_000 {
        wheel(&mut app, Wheel::Right, PLAIN, 20);
    }
    let cols = i64::from(app.ui.viewport.roll_cols);
    let last = app.ui.roll.scroll_tick;
    assert!(last > 0 && last + cols * 120 <= 4 * 3840 + 120 && last % 120 == 0);
    wheel(&mut app, Wheel::Right, PLAIN, 20);
    assert_eq!(app.ui.roll.scroll_tick, last, "stops at the pattern's end");
    for _ in 0..1_000 {
        wheel(&mut app, Wheel::Left, PLAIN, 20);
    }
    assert_eq!(app.ui.roll.scroll_tick, 0);

    // Ctrl-wheel zooms around the pointer column, as `z` / `Z` step.
    let ctrl = Modifiers {
        ctrl: true,
        ..PLAIN
    };
    wheel(&mut app, Wheel::Down, alt, 20);
    let grid_x = RollGeom::new(app.ui.viewport.body, LANE_ROWS).grid().x;
    let col = 30;
    let pivot = app.ui.roll.scroll_tick + i64::from(col) * 120;
    let zoom = app.ui.roll.zoom_index;
    wheel(&mut app, Wheel::Up, ctrl, grid_x + col);
    assert_eq!(app.ui.roll.zoom_index, zoom - 1, "up zooms in like `z`");
    let per_col = app.ui.roll.ticks_per_col();
    let under = app.ui.roll.scroll_tick + i64::from(col) * per_col;
    assert!(
        (under - pivot).abs() < per_col,
        "the pivot stays under the pointer"
    );
    assert!(status(&app).starts_with("Zoom "));
    wheel(&mut app, Wheel::Down, ctrl, grid_x + col);
    assert_eq!(app.ui.roll.zoom_index, zoom, "down zooms out like `Z`");
    assert_eq!(app.project, before);
    assert_eq!(app.history.undo_len(), 0);
    assert!(app.ui.view_pinned);
}

#[test]
fn roll_wheel_equals_scroll_keys_and_pins_the_view() {
    let (mut wheel_app, mut key_app) = (roll_app(vec![]), roll_app(vec![]));
    wheel(&mut wheel_app, Wheel::Down, PLAIN, 20);
    press(&mut key_app, "ctrl-e");
    wheel(
        &mut wheel_app,
        Wheel::Down,
        Modifiers { alt: true, ..PLAIN },
        20,
    );
    press(&mut key_app, "alt-l");
    assert_eq!(wheel_app.ui.roll, key_app.ui.roll);
    // A click edit after the wheel keeps the scroll; the next key reveals
    // the cursor.
    let at = cell(&wheel_app, 960, 60);
    double_click(&mut wheel_app, at, 50);
    assert_eq!(wheel_app.ui.roll.scroll_tick, 4 * 120);
    press(&mut wheel_app, "l");
    assert!(!wheel_app.ui.view_pinned);
}
