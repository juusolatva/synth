//! The wheel and the `view.scroll_*` keys (M12b S4): scrolling, zoom around
//! the pointer, view pinning and the frozen view during a drag.

use project::model::LoopRegion;

use super::hit::{body_of, set_body};
use super::pointer_arr::{BAR, cell, clip, down, drag, gesture, ruler_cell, song, up};
use super::{press, render, running};
use crate::{Action, App, ArrGeom, Modifiers, Pointer, PointerKind, Scope, Wheel, default_song};

/// An Arrangement screen of 100x30 with 20 tracks (more rows than fit).
fn tall_app() -> App {
    let mut app = App::recording(song(vec![clip(1, 0, BAR)]));
    set_body(&mut app, body_of(100, 30));
    press(&mut app, "1");
    for _ in 0..19 {
        press(&mut app, "T");
    }
    press(&mut app, "1");
    app.ui.arr.row = 0;
    app.ui.arr.row_top = 0;
    app.ui.arr.cursor_tick = 0;
    app.history.clear();
    app
}

fn wheel(app: &mut App, wheel: Wheel, mods: Modifiers, col: u16) {
    let row = ArrGeom::new(app.ui.viewport.body).lanes().y + 2;
    app.dispatch_pointer(Pointer {
        kind: PointerKind::Wheel(wheel),
        col,
        row,
        mods,
        within: None,
    });
}

const PLAIN: Modifiers = Modifiers {
    ctrl: false,
    alt: false,
    shift: false,
};
const ALT: Modifiers = Modifiers { alt: true, ..PLAIN };
const CTRL: Modifiers = Modifiers {
    ctrl: true,
    ..PLAIN
};

/// The scroll state of the Arrangement.
fn scroll_of(app: &App) -> (usize, i64) {
    (app.ui.arr.row_top, app.ui.arr.scroll_tick)
}

#[test]
fn wheel_scrolls_view_without_moving_cursor_and_clamps() {
    let mut app = tall_app();
    let before = app.project.clone();
    wheel(&mut app, Wheel::Down, PLAIN, 20);
    assert_eq!(scroll_of(&app), (3, 0), "three rows a notch");
    for _ in 0..10 {
        wheel(&mut app, Wheel::Down, PLAIN, 20);
    }
    assert_eq!(app.ui.arr.row_top, 20 - 11, "the last whole page of rows");
    for _ in 0..10 {
        wheel(&mut app, Wheel::Up, PLAIN, 20);
    }
    assert_eq!(app.ui.arr.row_top, 0);
    for _ in 0..10_000 {
        wheel(&mut app, Wheel::Right, PLAIN, 20);
    }
    let last = app.ui.arr.scroll_tick;
    assert!(last > 0 && last % 120 == 0);
    wheel(&mut app, Wheel::Right, PLAIN, 20);
    assert_eq!(app.ui.arr.scroll_tick, last, "stops at the song's end");
    for _ in 0..10_000 {
        wheel(&mut app, Wheel::Left, PLAIN, 20);
    }
    assert_eq!(app.ui.arr.scroll_tick, 0);
    assert_eq!((app.ui.arr.row, app.ui.arr.cursor_tick), (0, 0));
    assert_eq!(app.project, before);
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn wheel_equals_scroll_keys() {
    let (mut wheel_app, mut key_app) = (tall_app(), tall_app());
    for _ in 0..2 {
        wheel(&mut wheel_app, Wheel::Down, PLAIN, 20);
        press(&mut key_app, "ctrl-e");
    }
    wheel(&mut wheel_app, Wheel::Up, PLAIN, 20);
    press(&mut key_app, "ctrl-y");
    wheel(&mut wheel_app, Wheel::Down, ALT, 20);
    press(&mut key_app, "alt-l");
    wheel(&mut wheel_app, Wheel::Up, ALT, 20);
    wheel(&mut wheel_app, Wheel::Up, ALT, 20);
    press(&mut key_app, "alt-h");
    press(&mut key_app, "alt-h");
    assert_eq!(scroll_of(&wheel_app), scroll_of(&key_app));
    assert_eq!(scroll_of(&wheel_app), (3, 0));
    wheel(&mut wheel_app, Wheel::Down, ALT, 20);
    wheel(&mut wheel_app, Wheel::Down, ALT, 20);
    press(&mut key_app, "alt-l");
    press(&mut key_app, "alt-l");
    assert_eq!(scroll_of(&wheel_app), scroll_of(&key_app));
    assert_eq!(scroll_of(&key_app).1, 2 * 4 * 120);
}

#[test]
fn alt_wheel_and_scroll_left_right_are_horizontal() {
    let mut app = tall_app();
    wheel(&mut app, Wheel::Right, PLAIN, 20);
    assert_eq!(scroll_of(&app), (0, 4 * 120), "four columns a notch");
    wheel(&mut app, Wheel::Down, ALT, 20);
    assert_eq!(scroll_of(&app), (0, 8 * 120));
    wheel(&mut app, Wheel::Left, PLAIN, 20);
    wheel(&mut app, Wheel::Up, ALT, 20);
    assert_eq!(scroll_of(&app), (0, 0));
}

#[test]
fn ctrl_wheel_zooms_around_pointer_column() {
    let (mut wheel_app, mut key_app) = (tall_app(), tall_app());
    wheel_app.ui.arr.scroll_tick = 4_800;
    let lanes_x = ArrGeom::new(wheel_app.ui.viewport.body).lanes().x;
    let col = lanes_x + 20;
    let under = |app: &App| app.ui.arr.scroll_tick + 20 * app.ui.arr.ticks_per_col();
    let tick = under(&wheel_app);
    wheel(&mut wheel_app, Wheel::Up, CTRL, col);
    press(&mut key_app, "z");
    assert_eq!(wheel_app.ui.arr.zoom_index, key_app.ui.arr.zoom_index);
    assert_eq!(wheel_app.ui.arr.ticks_per_col(), 60);
    let moved = (under(&wheel_app) - tick).abs();
    assert!(moved < 120, "the tick under the pointer stayed: {moved}");
    wheel(&mut wheel_app, Wheel::Down, CTRL, col);
    press(&mut key_app, "Z");
    assert_eq!(wheel_app.ui.arr.zoom_index, key_app.ui.arr.zoom_index);
    assert!((under(&wheel_app) - tick).abs() < 120);
    assert_eq!(wheel_app.history.undo_len(), 0);
}

#[test]
fn wheel_then_edit_keeps_scroll_and_next_key_reveals_cursor() {
    let mut app = tall_app();
    app.project.loop_region = Some(LoopRegion {
        start: BAR,
        end: 2 * BAR,
    });
    for _ in 0..3 {
        wheel(&mut app, Wheel::Down, PLAIN, 20);
    }
    assert_eq!(app.ui.arr.row_top, 9);
    // A mouse edit that leaves the cursor row off screen: a loop marker.
    let end = ruler_cell(&app, 2 * BAR - 1);
    gesture(&mut app, end, &[(end.0 + 32, end.1)]);
    assert_eq!(app.history.undo_len(), 1, "the edit happened");
    assert_eq!(app.ui.arr.row_top, 9, "the scroll stayed");
    press(&mut app, "j");
    assert_eq!(app.ui.arr.row, 1);
    assert_eq!(app.ui.arr.row_top, 1, "a key reveals the cursor");
}

#[test]
fn drag_while_playing_keeps_scroll_fixed() {
    let (mut app, mut engine) = running(song(vec![clip(1, 0, BAR)]));
    set_body(&mut app, body_of(100, 30));
    press(&mut app, "1");
    press(&mut app, "space");
    let from = cell(&app, 0, 100);
    down(&mut app, from);
    drag(&mut app, (from.0 + 4, from.1));
    render(&mut engine, 12 * 24_000); // twelve beats: past the window
    app.tick(16);
    assert_eq!(app.ui.arr.scroll_tick, 0, "follow waits for the release");
    up(&mut app, (from.0 + 4, from.1));
    app.tick(32);
    assert!(app.ui.arr.scroll_tick > 0, "then it page-flips again");
}

#[test]
fn view_scroll_actions_in_help_and_table() {
    let names = [
        (Action::ViewScrollUp, "view.scroll_up", "ctrl-y"),
        (Action::ViewScrollDown, "view.scroll_down", "ctrl-e"),
        (Action::ViewScrollLeft, "view.scroll_left", "alt-h"),
        (Action::ViewScrollRight, "view.scroll_right", "alt-l"),
    ];
    let mut app = App::recording(default_song());
    app.dispatch(Action::HelpToggle);
    let groups = app.view().help.expect("the help is open").groups;
    let global = groups.iter().find(|g| g.scope == Scope::Global).unwrap();
    for (action, name, chord) in names {
        assert_eq!(action.name(), name);
        assert_eq!(name.parse::<Action>(), Ok(action));
        let entry = global.entries.iter().find(|e| e.action == action);
        let entry = entry.unwrap_or_else(|| panic!("{name} is in the help"));
        assert_eq!(entry.chords, chord);
    }
}
